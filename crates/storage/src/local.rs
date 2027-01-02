//! A folder of this computer: on a disk that somebody plugs in, or on a share that the system has connected already.
//!
//! The system itself could show these files. Mountli adds its own copies, the outbox and encrypted folders.

use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::UNIX_EPOCH,
};

use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt, stream};

use crate::{Entry, Error, Expect, Mark, Pieces, Progress, Result, Source, Space, Target, beside};

const PIECE: u64 = 1 << 20;
/// With a copy of the old file, a new version keeps what belongs to it, such as the coloured tags of Finder. Many disks
/// need no time for a copy, but not all, so a bigger one does not get it.
const COPIED: u64 = 64 << 20;
const AWAY: &str = "the folder is not there, maybe its disk is not connected";

#[derive(Clone, Debug)]
pub struct Local {
    folder: PathBuf,
    /// The disk that the folder is on, once something was in it.
    disk: Arc<Mutex<Option<u64>>>,
}

/// What goes wrong while the disk works. A server has a rule of its own for the errors of the system.
enum Fault {
    Disk(io::Error),
    Known(Error),
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Self::Disk(error)
    }
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        Self::Known(error)
    }
}

#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)]
fn disk(about: &Metadata) -> Option<u64> {
    Some(std::os::unix::fs::MetadataExt::dev(about))
}

/// On Windows, the letter of a disk goes together with it.
#[cfg(not(unix))]
fn disk(_about: &Metadata) -> Option<u64> {
    None
}

fn gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
}

/// Whether somewhere in this folder is something that no list shows. Nobody who deletes the folder knows about it.
fn hides_something(folder: &Path) -> io::Result<bool> {
    for item in fs::read_dir(folder)? {
        let item = item?;
        let kind = item.file_type()?;
        if item.file_name().to_str().is_none() || !(kind.is_dir() || kind.is_file() || kind.is_symlink()) {
            return Ok(true);
        }
        if kind.is_dir() && hides_something(&item.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The texts of the system contain paths, so none of them is passed on.
impl From<Fault> for Error {
    fn from(fault: Fault) -> Self {
        use io::ErrorKind as Kind;
        let error = match fault {
            Fault::Known(error) => return error,
            Fault::Disk(error) => error,
        };
        match error.kind() {
            Kind::NotFound | Kind::NotADirectory | Kind::IsADirectory => Self::Absent,
            Kind::AlreadyExists => Self::Exists,
            Kind::StorageFull | Kind::QuotaExceeded => Self::Full,
            Kind::PermissionDenied | Kind::ReadOnlyFilesystem => Self::Refused("no permission".to_owned()),
            Kind::InvalidFilename | Kind::InvalidInput => Self::Refused("the disk does not allow this name".to_owned()),
            // A disk that somebody has pulled out while it was in use.
            kind => Self::Unreachable(format!("the disk does not answer: {kind}")),
        }
    }
}

type Done<T> = std::result::Result<T, Fault>;

impl Local {
    pub fn new(target: &Target) -> Result<Self> {
        let typed = target.need("folder")?;
        let folder = match typed.strip_prefix("~").filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\'])) {
            Some(rest) => {
                let home = std::env::home_dir().ok_or_else(|| Error::Address("write the whole path".to_owned()))?;
                home.join(rest.trim_start_matches(['/', '\\']))
            }
            None => PathBuf::from(typed),
        };
        if !folder.is_absolute() {
            return Err(Error::Address("write the whole path of the folder, from the top".to_owned()));
        }
        Ok(Self { folder, disk: Arc::default() })
    }

    /// Everything here waits for a disk, which can take a moment.
    async fn work<T: Send + 'static>(&self, work: impl FnOnce(&Self) -> Done<T> + Send + 'static) -> Result<T> {
        let local = self.clone();
        let done = tokio::task::spawn_blocking(move || {
            // A disk that is not plugged in says "there is no such file" about everything. That must never look as if
            // somebody had deleted it all.
            let away = local.is_away();
            let answer = if away { Err(Error::Absent) } else { work(&local).map_err(Error::from) };
            if away || local.is_away() || matches!(answer, Err(Error::Absent)) && !local.folder.is_dir() {
                return Err(Error::Unreachable(AWAY.to_owned()));
            }
            answer
        });
        done.await.map_err(|error| Error::Here(error.to_string()))?
    }

    /// On Linux, the folder in which a disk appears often stays without the disk, and is empty then. That must not look
    /// as if somebody had deleted everything, and nothing new belongs in there.
    fn is_away(&self) -> bool {
        let Some(now) = fs::metadata(&self.folder).ok().as_ref().and_then(disk) else { return false };
        let mut before = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        if *before == Some(now) {
            return false;
        }
        if fs::read_dir(&self.folder).is_ok_and(|mut items| items.next().is_none()) {
            return before.is_some();
        }
        *before = Some(now);
        false
    }

    fn path(&self, path: &str) -> Result<PathBuf> {
        let mut found = self.folder.clone();
        for name in path.split('/').filter(|name| !name.is_empty()) {
            // On Windows, each of these would lead somewhere else.
            if name == ".." || name == "." || (cfg!(windows) && name.contains(['\\', ':'])) {
                return Err(Error::Refused("the disk does not allow this name".to_owned()));
            }
            found.push(name);
        }
        Ok(found)
    }

    fn entry(name: &str, about: &Metadata) -> Entry {
        let (folder, size, modified) = (about.is_dir(), about.len(), about.modified().ok());
        let time = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        Entry {
            name: name.to_owned(),
            folder,
            size: if folder { 0 } else { size },
            modified,
            mark: if folder { None } else { Mark::server(&format!("~{size}-{}", time.as_nanos())) },
        }
    }

    fn look_now(&self, path: &str, folder: bool) -> Result<Entry> {
        let about = fs::metadata(self.path(path)?).map_err(|error| Error::from(Fault::from(error)))?;
        if about.is_dir() != folder {
            return Err(Error::Absent);
        }
        Ok(Self::entry(path.rsplit('/').next().unwrap_or_default(), &about))
    }

    pub async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        let folder = folder.to_owned();
        self.work(move |local| {
            let mut found = Vec::new();
            for item in fs::read_dir(local.path(&folder)?)? {
                let item = item?;
                let name = item.file_name();
                let about = match fs::metadata(item.path()) {
                    Ok(about) => about,
                    // A link that leads nowhere, or something that has just been deleted. Every other error says nothing
                    // about the file, and whoever leaves it out would take it for deleted.
                    Err(error) if item.file_type().is_ok_and(|kind| kind.is_symlink()) || gone(&error) => continue,
                    Err(error) => return Err(error.into()),
                };
                // The others are neither files nor folders.
                if let Some(name) = name.to_str().filter(|_| about.is_dir() || about.is_file()) {
                    found.push(Self::entry(name, &about));
                }
            }
            // The disk may have been pulled out in the middle.
            fs::metadata(local.path(&folder)?)?;
            Ok(found)
        })
        .await
    }

    pub async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        let path = path.to_owned();
        self.work(move |local| Ok(local.look_now(&path, folder)?)).await
    }

    pub async fn stream(&self, file: &str, range: Range<u64>, mark: Option<&Mark>) -> Result<Pieces> {
        let (path, mark) = (file.to_owned(), mark.cloned());
        let file = self.work(move |local| {
            let file = File::open(local.path(&path)?)?;
            let about = file.metadata()?;
            if let Some(mark) = mark {
                Expect::Same(mark).check(Ok(Self::entry("", &about)))?;
            }
            Ok(file)
        });
        let pieces = stream::try_unfold((file.await?, range), |(mut file, range)| async move {
            if range.is_empty() {
                return Ok(None);
            }
            let read = tokio::task::spawn_blocking(move || {
                let mut piece = Vec::new();
                file.seek(SeekFrom::Start(range.start))?;
                Read::by_ref(&mut file).take((range.end - range.start).min(PIECE)).read_to_end(&mut piece)?;
                Ok::<_, Fault>((file, piece))
            });
            let (file, piece) = read.await.map_err(|error| Error::Here(error.to_string()))??;
            if piece.is_empty() {
                return Ok(None);
            }
            let rest = range.start + piece.len() as u64..range.end;
            Ok(Some((Bytes::from(piece), (file, rest))))
        });
        Ok(pieces.into_stream().boxed())
    }

    pub async fn replace(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        let path = file.to_owned();
        let expected = expect.clone();
        let (new, target) = self
            .work(move |local| {
                expected.check(local.look_now(&path, false))?;
                let path = local.path(&path)?;
                // A link stays a link, and the file behind it is replaced.
                let target = fs::canonicalize(&path).unwrap_or(path);
                let new = target.with_file_name(&beside("")[1..]);
                let old = fs::metadata(&target).ok();
                if old.as_ref().is_some_and(|old| old.len() <= COPIED) {
                    fs::copy(&target, &new)?;
                } else {
                    File::create_new(&new)?;
                    if let Some(old) = old {
                        let _ = fs::set_permissions(&new, old.permissions());
                    }
                }
                Ok((new, target))
            })
            .await?;
        let result = self.write(&new, source, progress).await;
        let (path, expect, old) = (file.to_owned(), expect.clone(), new.clone());
        let result = match result {
            Ok(()) => {
                self.work(move |local| {
                    expect.check(local.look_now(&path, false))?;
                    fs::rename(new, target)?;
                    Ok(local.look_now(&path, false)?)
                })
                .await
            }
            Err(error) => Err(error),
        };
        if result.is_err() {
            let _ = tokio::task::spawn_blocking(move || fs::remove_file(old)).await;
        }
        result
    }

    async fn write(&self, new: &Path, source: &Source, progress: &Progress) -> Result<()> {
        let path = new.to_owned();
        let mut file = self.work(move |_| Ok(File::options().write(true).truncate(true).open(path)?)).await?;
        let mut at = 0;
        while at < source.size() {
            let end = (at + PIECE).min(source.size());
            let piece = source.content().slice(at as usize..end as usize);
            progress.turn(piece.len(), || {}).await;
            file = self
                .work(move |_| {
                    file.write_all(&piece)?;
                    Ok(file)
                })
                .await?;
            progress.add(end - at);
            at = end;
        }
        let modified = source.modified;
        self.work(move |_| {
            if let Some(modified) = modified {
                let _ = file.set_modified(modified);
            }
            // After this, not even a disk that is pulled out takes it back.
            Ok(file.sync_all()?)
        })
        .await
    }

    pub async fn rename(&self, from: &str, to: &str, _: bool) -> Result<()> {
        let (from, to) = (from.to_owned(), to.to_owned());
        self.work(move |local| {
            let (from, to) = (local.path(&from)?, local.path(&to)?);
            fs::symlink_metadata(&from)?;
            // On most disks of a Mac or of Windows, `letter` and `Letter` are the same file, and it may still get the
            // other name.
            if fs::symlink_metadata(&to).is_ok() && fs::canonicalize(&from).ok() != fs::canonicalize(&to).ok() {
                return Err(Error::Exists.into());
            }
            Ok(fs::rename(from, to)?)
        })
        .await
    }

    pub async fn delete_file(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        let (file, mark) = (file.to_owned(), mark.cloned());
        self.work(move |local| {
            let entry = local.look_now(&file, false);
            match mark {
                Some(mark) => Expect::Same(mark).check(entry)?,
                None => entry.map(drop)?,
            }
            Ok(fs::remove_file(local.path(&file)?)?)
        })
        .await
    }

    pub async fn delete_folder(&self, folder: &str) -> Result<()> {
        let folder = folder.to_owned();
        self.work(move |local| {
            let path = local.path(&folder)?;
            if path == local.folder {
                return Err(Error::Refused("the folder of the location itself stays".to_owned()).into());
            }
            // A link goes, and never what it leads to.
            if fs::symlink_metadata(&path)?.is_symlink() {
                return Ok(fs::remove_file(path)?);
            }
            // Nobody was shown this. So the folder comes back, as if somebody else had worked in it.
            if hides_something(&path)? {
                return Err(Error::Changed.into());
            }
            Ok(fs::remove_dir_all(path)?)
        })
        .await
    }

    pub async fn create_folder(&self, folder: &str) -> Result<()> {
        let folder = folder.to_owned();
        self.work(move |local| {
            let path = local.path(&folder)?;
            match fs::create_dir(&path) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
                answer => Ok(answer?),
            }
        })
        .await
    }

    pub async fn space(&self) -> Result<Option<Space>> {
        self.work(move |local| {
            let (free, total) = (fs4::available_space(&local.folder)?, fs4::total_space(&local.folder)?);
            Ok(Some(Space { free, total }))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Provider, Secrets, Storage};

    fn target(folder: &str) -> Target {
        Target::new(Provider::Local, &[("folder", folder)])
    }

    async fn put(storage: &Storage, path: &str, expect: Expect, text: &str) -> Result<Entry> {
        storage.replace(path, &expect, &Source::bytes(text.to_owned()), &Progress::default()).await
    }

    #[tokio::test]
    async fn only_a_whole_path_is_a_folder() {
        for wrong in ["", "photos", "./photos", "~anna/photos"] {
            assert!(matches!(Local::new(&target(wrong)), Err(Error::Address(_))), "{wrong}");
        }
        assert!(Local::new(&target("~/Pictures")).unwrap().folder.is_absolute());
    }

    #[tokio::test]
    async fn a_disk_that_is_not_there_has_lost_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let disk = dir.path().join("Disk");
        fs::create_dir(&disk).unwrap();
        fs::write(disk.join("a.txt"), "one").unwrap();
        let local = Local::new(&target(disk.to_str().unwrap())).unwrap();
        assert_eq!(local.list("/").await.unwrap().len(), 1);
        assert_eq!(local.look("/b.txt", false).await, Err(Error::Absent));
        fs::rename(&disk, dir.path().join("Gone")).unwrap();
        assert!(matches!(local.list("/").await, Err(Error::Unreachable(_))));
        assert!(matches!(local.look("/a.txt", false).await, Err(Error::Unreachable(_))));
        assert!(matches!(local.create_folder("/New").await, Err(Error::Unreachable(_))));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_disk_that_leaves_its_folder_behind_has_lost_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let local = Local::new(&target(dir.path().to_str().unwrap())).unwrap();
        assert!(local.list("/").await.unwrap().is_empty());
        fs::write(dir.path().join("a.txt"), "one").unwrap();
        assert_eq!(local.list("/").await.unwrap().len(), 1);
        // Everything deleted on the same disk is deleted.
        fs::remove_file(dir.path().join("a.txt")).unwrap();
        assert!(local.list("/").await.unwrap().is_empty());
        // Only the administrator can take a disk away, so this only looks like it.
        *local.disk.lock().unwrap() = Some(u64::MAX);
        assert!(matches!(local.list("/").await, Err(Error::Unreachable(_))));
        assert!(matches!(local.look("/a.txt", false).await, Err(Error::Unreachable(_))));
        assert!(matches!(local.create_folder("/New").await, Err(Error::Unreachable(_))));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        // Another disk, or the same one with another number.
        fs::write(dir.path().join("b.txt"), "two").unwrap();
        assert_eq!(local.list("/").await.unwrap()[0].name, "b.txt");
    }

    /// A list without some of the files would mean that they were deleted, and a second copy of them would go as well.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_that_cannot_be_looked_at_is_not_gone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Work");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.txt"), "one").unwrap();
        // The names can be read, and nothing else.
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o400)).unwrap();
        let looked = fs::metadata(folder.join("a.txt"));
        let local = Local::new(&target(dir.path().to_str().unwrap())).unwrap();
        let listed = local.list("/Work").await;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        // The administrator may do everything.
        assert!(looked.is_ok() || listed.is_err(), "{listed:?}");
        assert_eq!(local.list("/Work").await.unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_with_something_that_nobody_was_shown_stays() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("Old/Deep")).unwrap();
        fs::write(dir.path().join("Old/a.txt"), "one").unwrap();
        let hidden = dir.path().join("Old/Deep/s");
        let _socket = std::os::unix::net::UnixListener::bind(&hidden).unwrap();
        let local = Local::new(&target(dir.path().to_str().unwrap())).unwrap();
        assert_eq!(local.delete_folder("/Old").await, Err(Error::Changed));
        assert!(dir.path().join("Old/a.txt").is_file());
        fs::remove_file(hidden).unwrap();
        #[cfg(target_os = "linux")]
        {
            use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
            let old = dir.path().join("Old/Deep").join(OsStr::from_bytes(b"Gr\xfcsse.txt"));
            fs::write(&old, "from long ago").unwrap();
            assert!(local.list("/Old/Deep").await.unwrap().is_empty());
            assert_eq!(local.delete_folder("/Old").await, Err(Error::Changed));
            fs::remove_file(old).unwrap();
        }
        local.delete_folder("/Old").await.unwrap();
        assert!(!dir.path().join("Old").exists());
    }

    #[tokio::test]
    async fn nothing_leads_out_of_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("in")).unwrap();
        fs::write(dir.path().join("out.txt"), "secret").unwrap();
        let storage = Storage::new(&target(dir.path().join("in").to_str().unwrap()), &Secrets::default()).unwrap();
        assert!(storage.look("/../out.txt", false).await.is_err());
        assert!(storage.delete_file("/../out.txt", None).await.is_err());
        assert!(storage.delete_folder("/").await.is_err());
        assert!(dir.path().join("in").is_dir() && dir.path().join("out.txt").is_file());
    }

    #[tokio::test]
    async fn a_new_version_is_still_the_same_file_for_others() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(&target(dir.path().to_str().unwrap()), &Secrets::default()).unwrap();
        let mark = put(&storage, "/a.sh", Expect::Absent, "one").await.unwrap().mark.unwrap();
        // The same size in the same second is still another version.
        let second = put(&storage, "/a.sh", Expect::Same(mark.clone()), "two").await.unwrap().mark.unwrap();
        assert!(!second.same(&mark));
        assert_eq!(put(&storage, "/a.sh", Expect::Same(mark), "six").await, Err(Error::Changed));
        assert_eq!(storage.rename("/a.sh", "/A.sh", false).await, Ok(()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            fs::set_permissions(dir.path().join("A.sh"), fs::Permissions::from_mode(0o750)).unwrap();
            fs::create_dir(dir.path().join("Real")).unwrap();
            fs::write(dir.path().join("Real/b.txt"), "b").unwrap();
            symlink(dir.path().join("A.sh"), dir.path().join("link")).unwrap();
            symlink(dir.path().join("Real"), dir.path().join("Linked")).unwrap();
            symlink(dir.path().join("nowhere"), dir.path().join("broken")).unwrap();
            put(&storage, "/link", Expect::Same(second), "four").await.unwrap();
            assert!(fs::symlink_metadata(dir.path().join("link")).unwrap().is_symlink());
            assert_eq!(fs::read_to_string(dir.path().join("A.sh")).unwrap(), "four");
            assert_eq!(fs::metadata(dir.path().join("A.sh")).unwrap().permissions().mode() & 0o777, 0o750);
            storage.delete_folder("/Linked").await.unwrap();
            assert!(dir.path().join("Real/b.txt").is_file());
            let mut names: Vec<_> = storage.list("/").await.unwrap().into_iter().map(|entry| entry.name).collect();
            names.sort();
            assert_eq!(names, ["A.sh", "Real", "link"]);
        }
    }
}
