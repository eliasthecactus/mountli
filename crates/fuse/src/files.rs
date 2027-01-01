//! The answers to the kernel.

use std::{
    collections::HashMap,
    ffi::OsStr,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use fuser::{
    Errno, FileAttr, FileHandle, FileType, Filesystem, FopenFlags, Generation, INodeNo, InitFlags, KernelConfig,
    LockOwner, Mode, OpenFlags, Owner, RenameFlags, ReplyAttr, ReplyCreate, ReplyData, ReplyDirectory,
    ReplyDirectoryPlus, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyStatfs, ReplyStatx, ReplyWrite, Request,
    SecurityContext, SetAttr, StatxMask, TimeOrNow, WriteFlags,
};
use mountli_files::{Files, Handle, Item};
use mountli_storage::Error;
use tokio::runtime;

/// How long the kernel may use names and sizes without asking. Mountli calls if something changes before that.
const FRESH: Duration = Duration::from_secs(1);
/// What a location offers if the server says nothing. Programs want a number before they copy.
const PLENTY: u64 = 1 << 40;
const BLOCK: u32 = 4_096;

pub struct Answers {
    files: Files,
    runtime: runtime::Handle,
    open: Arc<Mutex<HashMap<u64, Arc<Handle>>>>,
    next: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn number(error: &Error) -> Errno {
    match error {
        Error::Absent => Errno::ENOENT,
        Error::Exists => Errno::EEXIST,
        Error::Full => Errno::ENOSPC,
        Error::Login | Error::Password | Error::Refused(_) | Error::Locked(_) => Errno::EACCES,
        Error::Changed => Errno::ESTALE,
        _ => {
            tracing::warn!("a program got an error: {}", error.kind());
            Errno::EIO
        }
    }
}

fn about(item: &Item) -> FileAttr {
    FileAttr {
        ino: INodeNo(item.id),
        size: item.size,
        blocks: item.size.div_ceil(512),
        atime: item.modified,
        mtime: item.modified,
        ctime: item.modified,
        crtime: UNIX_EPOCH,
        kind: if item.folder { FileType::Directory } else { FileType::RegularFile },
        perm: if item.folder {
            0o700
        } else if item.taken.is_some() {
            0o400
        } else {
            0o600
        },
        nlink: 1,
        uid: rustix::process::getuid().as_raw(),
        gid: rustix::process::getgid().as_raw(),
        rdev: 0,
        blksize: 256 * 1024,
        flags: 0,
    }
}

impl Answers {
    pub fn new(files: Files, runtime: runtime::Handle) -> Self {
        Self { files, runtime, open: Arc::default(), next: AtomicU64::new(1) }
    }

    fn handle(&self, handle: FileHandle) -> Option<Arc<Handle>> {
        lock(&self.open).get(&handle.0).cloned()
    }

    fn keep(&self, handle: Handle) -> FileHandle {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.open).insert(number, Arc::new(handle));
        FileHandle(number)
    }

    fn remove(&self, parent: INodeNo, name: &OsStr, folder: bool, reply: ReplyEmpty) {
        let Some(name) = name.to_str().map(str::to_owned) else { return reply.error(Errno::ENOENT) };
        let files = self.files.clone();
        self.runtime.spawn(async move {
            let work = async {
                let item = files.find(parent.0, &name).await.map_err(|error| number(&error))?;
                match (folder, item.folder) {
                    (true, false) => return Err(Errno::ENOTDIR),
                    (false, true) => return Err(Errno::EISDIR),
                    // Something that nobody here has seen must not disappear with the folder.
                    (true, true) if !files.list(item.id).await.map_err(|error| number(&error))?.is_empty() => {
                        return Err(Errno::ENOTEMPTY);
                    }
                    _ => {}
                }
                files.remove(item.id, false).map_err(|error| number(&error))
            };
            match work.await {
                Ok(()) => reply.ok(),
                Err(error) => reply.error(error),
            }
        });
    }
}

fn writes(flags: OpenFlags) -> bool {
    flags.acc_mode() != fuser::OpenAccMode::O_RDONLY
}

impl Filesystem for Answers {
    fn init(&mut self, _: &Request, config: &mut KernelConfig) -> std::io::Result<()> {
        // Without the first, the kernel asks for every single file of a folder again. With the last, a program that
        // empties a file while opening it does so in one step.
        let wanted = [
            InitFlags::FUSE_DO_READDIRPLUS,
            InitFlags::FUSE_READDIRPLUS_AUTO,
            InitFlags::FUSE_ATOMIC_O_TRUNC,
            InitFlags::FUSE_BIG_WRITES,
        ];
        for ability in wanted {
            let _ = config.add_capabilities(ability);
        }
        let _ = config.set_max_readahead(1 << 20);
        let _ = config.set_max_write(1 << 20);
        Ok(())
    }

    fn lookup(&self, _: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let Some(name) = name.to_str().map(str::to_owned) else { return reply.error(Errno::ENOENT) };
        let files = self.files.clone();
        self.runtime.spawn(async move {
            match files.find(parent.0, &name).await {
                Ok(item) => reply.entry(&FRESH, &about(&item), Generation(0)),
                Err(error) => reply.error(number(&error)),
            }
        });
    }

    fn getattr(&self, _: &Request, file: INodeNo, _: Option<FileHandle>, reply: ReplyAttr) {
        match self.files.about(file.0) {
            Ok(item) => reply.attr(&FRESH, &about(&item)),
            Err(error) => reply.error(number(&error)),
        }
    }

    fn setattr(&self, _: &Request, file: INodeNo, changes: SetAttr, _: Option<FileHandle>, _: bool, reply: ReplyAttr) {
        let files = self.files.clone();
        self.runtime.spawn(async move {
            let work = async {
                if let Some(size) = changes.size {
                    files.set_size(file.0, size).await?;
                }
                match changes.mtime {
                    Some(TimeOrNow::SpecificTime(time)) => files.set_modified(file.0, time)?,
                    Some(TimeOrNow::Now) => files.set_modified(file.0, SystemTime::now())?,
                    None => {}
                }
                // Owner and rights exist only here. Programs that set them while copying should not fail.
                files.about(file.0)
            };
            match work.await {
                Ok(item) => reply.attr(&FRESH, &about(&item)),
                Err(error) => reply.error(number(&error)),
            }
        });
    }

    fn mkdir(
        &self,
        _: &Request,
        parent: INodeNo,
        name: &OsStr,
        _: Mode,
        _: Mode,
        _: Owner,
        _: &[SecurityContext<'_>],
        reply: ReplyEntry,
    ) {
        let Some(name) = name.to_str() else { return reply.error(Errno::EINVAL) };
        match self.files.create_folder(parent.0, name) {
            Ok(item) => reply.entry(&FRESH, &about(&item), Generation(0)),
            Err(error) => reply.error(number(&error)),
        }
    }

    fn unlink(&self, _: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        self.remove(parent, name, false, reply);
    }

    fn rmdir(&self, _: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        self.remove(parent, name, true, reply);
    }

    fn rename(
        &self,
        _: &Request,
        parent: INodeNo,
        name: &OsStr,
        new_parent: INodeNo,
        new_name: &OsStr,
        flags: RenameFlags,
        _: Option<Owner>,
        reply: ReplyEmpty,
    ) {
        if !(flags - RenameFlags::RENAME_NOREPLACE).is_empty() {
            return reply.error(Errno::EINVAL);
        }
        let (Some(name), Some(new_name)) = (name.to_str().map(str::to_owned), new_name.to_str().map(str::to_owned))
        else {
            return reply.error(Errno::EINVAL);
        };
        let replace = !flags.contains(RenameFlags::RENAME_NOREPLACE);
        let files = self.files.clone();
        self.runtime.spawn(async move {
            let work = async {
                let item = files.find(parent.0, &name).await?;
                files.rename(item.id, new_parent.0, &new_name, replace)
            };
            match work.await {
                Ok(()) => reply.ok(),
                Err(error) => reply.error(number(&error)),
            }
        });
    }

    fn create(
        &self,
        _: &Request,
        parent: INodeNo,
        name: &OsStr,
        _: Mode,
        _: Mode,
        _: OpenFlags,
        _: bool,
        _: Owner,
        _: &[SecurityContext<'_>],
        reply: ReplyCreate,
    ) {
        let Some(name) = name.to_str() else { return reply.error(Errno::EINVAL) };
        let created = self.files.create_file(parent.0, name);
        match created.and_then(|handle| Ok((self.files.about(handle.id())?, handle))) {
            Ok((item, handle)) => {
                let handle = self.keep(handle);
                reply.created(&FRESH, &about(&item), Generation(0), handle, FopenFlags::FOPEN_KEEP_CACHE);
            }
            Err(error) => reply.error(number(&error)),
        }
    }

    fn open(&self, _: &Request, file: INodeNo, flags: OpenFlags, _: bool, reply: ReplyOpen) {
        let handle = match self.files.open_file(file.0, writes(flags)) {
            Ok(handle) => self.keep(handle),
            Err(error) => return reply.error(number(&error)),
        };
        if flags.0 & rustix::fs::OFlags::TRUNC.bits() as i32 == 0 {
            return reply.opened(handle, FopenFlags::FOPEN_KEEP_CACHE);
        }
        let (files, open) = (self.files.clone(), self.open.clone());
        self.runtime.spawn(async move {
            match files.set_size(file.0, 0).await {
                Ok(()) => reply.opened(handle, FopenFlags::empty()),
                Err(error) => {
                    lock(&open).remove(&handle.0);
                    reply.error(number(&error));
                }
            }
        });
    }

    fn read(
        &self,
        _: &Request,
        _: INodeNo,
        handle: FileHandle,
        offset: u64,
        size: u32,
        _: OpenFlags,
        _: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let Some(handle) = self.handle(handle) else { return reply.error(Errno::EBADF) };
        let files = self.files.clone();
        self.runtime.spawn(async move {
            match files.read(&handle, offset..offset + u64::from(size)).await {
                Ok(bytes) => reply.data(&bytes),
                Err(error) => reply.error(number(&error)),
            }
        });
    }

    fn write(
        &self,
        _: &Request,
        _: INodeNo,
        handle: FileHandle,
        offset: u64,
        bytes: &[u8],
        _: WriteFlags,
        _: OpenFlags,
        _: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        let Some(handle) = self.handle(handle) else { return reply.error(Errno::EBADF) };
        let (files, bytes) = (self.files.clone(), bytes.to_vec());
        self.runtime.spawn(async move {
            match files.write(&handle, offset, &bytes).await {
                Ok(()) => reply.written(bytes.len() as u32),
                Err(error) => reply.error(number(&error)),
            }
        });
    }

    /// Every write has already arrived when the program closes the file.
    fn flush(&self, _: &Request, _: INodeNo, _: FileHandle, _: LockOwner, reply: ReplyEmpty) {
        reply.ok();
    }

    fn fsync(&self, _: &Request, _: INodeNo, handle: FileHandle, _: bool, reply: ReplyEmpty) {
        let Some(handle) = self.handle(handle) else { return reply.error(Errno::EBADF) };
        let files = self.files.clone();
        self.runtime.spawn_blocking(move || match files.save(&handle) {
            Ok(()) => reply.ok(),
            Err(error) => reply.error(number(&error)),
        });
    }

    fn release(
        &self,
        _: &Request,
        _: INodeNo,
        handle: FileHandle,
        _: OpenFlags,
        _: Option<LockOwner>,
        _: bool,
        reply: ReplyEmpty,
    ) {
        lock(&self.open).remove(&handle.0);
        reply.ok();
    }

    /// The kernel then uses `getattr`, which says the same.
    fn statx(&self, _: &Request, _: INodeNo, _: Option<FileHandle>, _: StatxMask, reply: ReplyStatx) {
        reply.error(Errno::ENOSYS);
    }

    fn statfs(&self, _: &Request, _: INodeNo, reply: ReplyStatfs) {
        let files = self.files.clone();
        self.runtime.spawn(async move {
            let (free, total) = files.space().await.map_or((PLENTY, PLENTY), |space| (space.free, space.total));
            let block = u64::from(BLOCK);
            reply.statfs(total / block, free / block, free / block, 0, 0, BLOCK, 255, BLOCK);
        });
    }

    fn readdir(&self, _: &Request, folder: INodeNo, _: FileHandle, offset: u64, mut reply: ReplyDirectory) {
        let files = self.files.clone();
        self.runtime.spawn(async move {
            match rows(&files, folder.0, offset).await {
                Ok(rows) => {
                    for (place, name, item) in rows.into_iter().skip(offset as usize) {
                        if reply.add(INodeNo(item.id), place, about(&item).kind, name) {
                            break;
                        }
                    }
                    reply.ok();
                }
                Err(error) => reply.error(number(&error)),
            }
        });
    }

    fn readdirplus(&self, _: &Request, folder: INodeNo, _: FileHandle, offset: u64, mut reply: ReplyDirectoryPlus) {
        let files = self.files.clone();
        self.runtime.spawn(async move {
            match rows(&files, folder.0, offset).await {
                Ok(rows) => {
                    for (place, name, item) in rows.into_iter().skip(offset as usize) {
                        if reply.add(place, name, &FRESH, &about(&item), Generation(0)) {
                            break;
                        }
                    }
                    reply.ok();
                }
                Err(error) => reply.error(number(&error)),
            }
        });
    }
}

/// Everything in a folder, each with the place where the next question goes on.
async fn rows(files: &Files, folder: u64, offset: u64) -> Result<Vec<(u64, String, Item)>, Error> {
    // The rest of a long folder comes from the same listing as its beginning.
    let items = if offset == 0 { files.list(folder).await? } else { files.known(folder)? };
    let this = files.about(folder)?;
    let parent = files.about(this.parent)?;
    let all = [(".".to_owned(), this), ("..".to_owned(), parent)].into_iter();
    let all = all.chain(items.into_iter().map(|item| (item.name.clone(), item)));
    Ok(all.enumerate().map(|(place, (name, item))| (place as u64 + 1, name, item)).collect())
}
