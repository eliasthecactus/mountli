//! Mountli and the real rclone work on the same folders, in turns. See `crypt/run.sh`.
#![allow(clippy::unwrap_used)]

mod turns;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

use mountli_storage::{Error, Expect, Progress, Provider, Secrets, Source, Storage, Target};
use mountli_testserver::{KNOWN_PASSWORD, TestServer};
use tempfile::TempDir;
use turns::{
    Expected,
    Step::{self, Delete, File, Folder, Move},
    content, mountli, seen, to_disk, to_server,
};

const SECOND: &str = "ein zweites, auch öffentliches: 100% \"\\'";

/// The settings of a folder, once for Mountli and once for rclone.
struct Way {
    second: &'static str,
    options: &'static [(&'static str, &'static str)],
    rclone: &'static [(&'static str, &'static str)],
}

const WAYS: [Way; 7] = [
    Way { second: "", options: &[], rclone: &[] },
    Way { second: SECOND, options: &[], rclone: &[] },
    Way { second: "", options: &[("vaultFolders", "off")], rclone: &[("directory_name_encryption", "false")] },
    Way { second: SECOND, options: &[("vaultNames", "off")], rclone: &[("filename_encryption", "off")] },
    Way {
        second: "",
        options: &[("vaultNames", "off"), ("vaultSuffix", "none")],
        rclone: &[("filename_encryption", "off"), ("suffix", "none")],
    },
    Way { second: SECOND, options: &[("vaultNames", "obfuscate")], rclone: &[("filename_encryption", "obfuscate")] },
    Way { second: "", options: &[("vaultEncoding", "base64")], rclone: &[("filename_encoding", "base64")] },
];

/// The real program, with a configuration that only this test knows.
struct Rclone {
    work: TempDir,
}

impl Rclone {
    fn new(way: &Way) -> Self {
        let it = Self { work: tempfile::tempdir().unwrap() };
        fs::create_dir(it.folder()).unwrap();
        let folder = it.folder();
        let mut lines = vec![
            "[secret]".to_owned(),
            "type = crypt".to_owned(),
            format!("remote = {}", folder.to_str().unwrap()),
            format!("password = {}", it.obscured(&KNOWN_PASSWORD)),
        ];
        if !way.second.is_empty() {
            lines.push(format!("password2 = {}", it.obscured(way.second)));
        }
        lines.extend(way.rclone.iter().map(|(name, value)| format!("{name} = {value}")));
        fs::write(it.config(), lines.join("\n")).unwrap();
        it
    }

    fn folder(&self) -> PathBuf {
        self.work.path().join("folder")
    }

    fn config(&self) -> PathBuf {
        self.work.path().join("rclone.conf")
    }

    fn obscured(&self, password: &str) -> String {
        self.run(&["obscure", "-"], password.as_bytes()).trim().to_owned()
    }

    fn run(&self, arguments: &[&str], input: &[u8]) -> String {
        let program = std::env::var_os("MOUNTLI_RCLONE").expect("MOUNTLI_RCLONE, see crypt/run.sh");
        let mut command = Command::new(program);
        // Nothing of the person whose computer this is.
        for (name, _) in std::env::vars().filter(|(name, _)| name.starts_with("RCLONE_")) {
            command.env_remove(name);
        }
        command.arg("--config").arg(self.config()).args(arguments);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let answer = child.wait_with_output().unwrap();
        let errors = String::from_utf8_lossy(&answer.stderr);
        assert!(answer.status.success(), "{arguments:?}: {errors}");
        // What it cannot read is only a note, and it goes on without it.
        assert!(!errors.contains("Skipping"), "{arguments:?}: {errors}");
        String::from_utf8(answer.stdout).unwrap()
    }

    fn take(&self, steps: &[Step]) {
        let at = |path: &str| format!("secret:{}", &path[1..]);
        for step in steps {
            match step {
                Folder(path) => self.run(&["mkdir", &at(path)], b""),
                File(path, size, seed) => self.run(&["rcat", &at(path)], &content(*size, *seed)),
                Move(from, to) => self.run(&["moveto", &at(from), &at(to)], b""),
                Delete(path) => {
                    let folder = self.run(&["lsf", "--dirs-only", "-R", "secret:"], b"");
                    let folder = folder.lines().any(|line| line.trim_end_matches('/') == &path[1..]);
                    self.run(&[if folder { "purge" } else { "deletefile" }, &at(path)], b"")
                }
            };
        }
    }

    /// Everything that rclone sees, after it has read all of the content.
    fn seen(&self) -> BTreeSet<String> {
        let mut lines = BTreeSet::from(["/\tfolder".to_owned()]);
        let folders = self.run(&["lsf", "--dirs-only", "-R", "secret:"], b"");
        lines.extend(folders.lines().map(|folder| format!("/{}\tfolder", folder.trim_end_matches('/'))));
        let sizes = self.run(&["lsf", "--files-only", "-R", "--format", "ps", "--separator", "\t", "secret:"], b"");
        let sizes: BTreeMap<&str, &str> = sizes.lines().map(|line| line.rsplit_once('\t').unwrap()).collect();
        let sums = self.run(&["hashsum", "sha256", "--download", "secret:"], b"");
        let sums: Vec<(&str, &str)> = sums.lines().map(|line| line.split_once("  ").unwrap()).collect();
        assert_eq!(sums.len(), sizes.len());
        lines.extend(sums.into_iter().map(|(sum, path)| format!("/{path}\t{}\t{sum}", sizes[path])));
        lines
    }

    /// Its own comparison with files that are not encrypted.
    fn check(&self, expected: &Expected) {
        let plain = self.work.path().join("plain");
        let _ = fs::remove_dir_all(&plain);
        fs::create_dir(&plain).unwrap();
        for (path, content) in &expected.all {
            let path = plain.join(&path[1..]);
            match content {
                Some(content) => {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, content).unwrap();
                }
                None => fs::create_dir_all(path).unwrap(),
            }
        }
        self.run(&["cryptcheck", plain.to_str().unwrap(), "secret:"], b"");
    }
}

fn open(server: &TestServer, way: &Way) -> Storage {
    let address = server.address();
    let secrets = [("vault", KNOWN_PASSWORD.as_str()), ("vaultSalt", way.second)];
    let secrets = Secrets(secrets.map(|(name, value)| (name.to_owned(), value.to_owned())).into());
    let all = [way.options, &[("address", &address), ("vault", "rclone")]].concat();
    Storage::new(&Target::new(Provider::WebDav, &all), &secrets).unwrap()
}

/// With an accent at the end, and 143 bytes, which is the longest that fits.
fn longest(name: &str) -> String {
    format!("{name} {}é", "n".repeat(143 - name.len() - 3))
}

/// Everything that is special in this format: sizes around a piece, names around the limit, accents, and times.
fn first() -> Vec<Step> {
    let mut steps = vec![
        Folder("/Empty".to_owned()),
        Folder("/Folder".to_owned()),
        Folder("/Folder/Inside".to_owned()),
        Folder("/Folder/Inside/Deep".to_owned()),
        Folder(format!("/{}", longest("Folder"))),
        File(format!("/{}/a.txt", longest("Folder")), 40_000, 1),
        File("/Folder/Inside/Deep/a.txt".to_owned(), 5, 2),
        File(format!("/Folder/{}", longest("File")), 70_000, 3),
        File("/Folder/Gr\u{fc}sse.txt".to_owned(), 10, 4),
        File("/Folder/Gru\u{308}sse 2.txt".to_owned(), 20, 5),
        File("/日本語 🏔️.txt".to_owned(), 30, 6),
        File("/.hidden & more, 100% #1 'x'.txt".to_owned(), 40, 7),
        File("/two  spaces  .txt".to_owned(), 50, 7),
        File("/Folder/report-v2001-02-03-040506-123.txt".to_owned(), 60, 7),
        File("/Folder/report-v2001-02-30-040506-123.txt".to_owned(), 80, 7),
        Folder("/Folder-v2001-02-03-040506-123".to_owned()),
        File("/exactly 16 bytes".to_owned(), 90, 7),
    ];
    let sizes = [0, 1, 65_535, 65_536, 65_537, 131_072, 131_073, 1_000_003, 5_000_000];
    steps.extend(sizes.iter().map(|size| File(format!("/{size}.bin"), *size, 8)));
    steps
}

fn second() -> Vec<Step> {
    vec![
        File("/65536.bin".to_owned(), 65_537, 20),
        File("/65537.bin".to_owned(), 0, 21),
        File("/0.bin".to_owned(), 65_536, 21),
        File(format!("/Folder/{}", longest("File")), 65_536, 22),
        File("/Empty/new.txt".to_owned(), 100_000, 23),
        Folder("/Empty/New".to_owned()),
        Folder("/Gru\u{308}ne Ordner".to_owned()),
        File("/Gru\u{308}ne Ordner/a.txt".to_owned(), 7, 24),
        Move("/Folder/Inside".to_owned(), "/Empty/Moved".to_owned()),
        Move(format!("/{}", longest("Folder")), "/Short".to_owned()),
        Move("/Empty/New".to_owned(), format!("/{}", longest("New"))),
        Move(format!("/Folder/{}", longest("File")), "/Folder/short.bin".to_owned()),
        Move("/1.bin".to_owned(), format!("/Short/{}", longest("One"))),
        Move(
            "/Folder/report-v2001-02-03-040506-123.txt".to_owned(),
            "/Folder/new-v2002-02-03-040506-123.tar.gz".to_owned(),
        ),
        Move("/exactly 16 bytes".to_owned(), "/other-v2003-02-03-040506-123".to_owned()),
        Delete("/65535.bin".to_owned()),
        Delete("/131072.bin".to_owned()),
    ]
}

fn third() -> Vec<Step> {
    vec![
        Move("/Empty/Moved".to_owned(), "/Folder/Back".to_owned()),
        File("/Folder/Back/Deep/a.txt".to_owned(), 65_537, 40),
        File(format!("/{}/a.txt", longest("New")), 3, 41),
        File("/65536.bin".to_owned(), 65_536, 42),
        File("/Folder/new-v2002-02-03-040506-123.tar.gz".to_owned(), 8, 43),
        Delete("/Short".to_owned()),
        Delete("/Empty".to_owned()),
    ]
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs rclone, see crypt/run.sh"]
async fn a_folder_of_rclone_is_read_and_changed() {
    for way in &WAYS {
        let what = format!("{:?}", way.rclone);
        let (rclone, server, mut expected) = (Rclone::new(way), TestServer::empty().unwrap(), Expected::default());

        expected.take(&first());
        rclone.take(&first());
        assert_eq!(rclone.seen(), expected.lines(), "{what}: rclone itself");
        to_server(&rclone.folder(), &server);
        let storage = open(&server, way);
        assert_eq!(storage.test().await, Ok(()), "{what}: the password is right");
        assert_eq!(seen(&storage).await, expected.lines(), "{what}: Mountli reads");

        expected.take(&second());
        mountli(&storage, &second()).await;
        assert_eq!(seen(&storage).await, expected.lines(), "{what}: Mountli changes");
        to_disk(&server, &rclone.folder());
        assert_eq!(rclone.seen(), expected.lines(), "{what}: rclone reads what Mountli changed");
        rclone.check(&expected);

        expected.take(&third());
        rclone.take(&third());
        assert_eq!(rclone.seen(), expected.lines(), "{what}: rclone changes it again");
        to_server(&rclone.folder(), &server);
        assert_eq!(seen(&storage).await, expected.lines(), "{what}: Mountli reads again");
        assert_eq!(seen(&open(&server, way)).await, expected.lines(), "{what}: another device reads");
        println!("{what}: {} things", expected.all.len());
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs rclone, see crypt/run.sh"]
async fn a_folder_of_mountli_is_read_and_changed_by_rclone() {
    for way in &WAYS {
        let what = format!("{:?}", way.rclone);
        let (rclone, server, mut expected) = (Rclone::new(way), TestServer::empty().unwrap(), Expected::default());
        let storage = open(&server, way);
        storage.create_vault().await.unwrap();
        for (number, steps) in [first(), second(), third()].iter().enumerate() {
            expected.take(steps);
            mountli(&storage, steps).await;
            assert_eq!(seen(&storage).await, expected.lines(), "{what} {number}: Mountli");
            to_disk(&server, &rclone.folder());
            assert_eq!(rclone.seen(), expected.lines(), "{what} {number}: rclone reads");
            rclone.check(&expected);
        }
        let last =
            [Folder("/Last".to_owned()), File("/Last/a.txt".to_owned(), 50_000, 60), Delete("/Folder".to_owned())];
        expected.take(&last);
        rclone.take(&last);
        assert_eq!(rclone.seen(), expected.lines(), "{what}: rclone changes");
        to_server(&rclone.folder(), &server);
        assert_eq!(seen(&storage).await, expected.lines(), "{what}: Mountli reads again");
    }
}

/// What the real program makes of every length of a name, and of names that differ only in capital letters.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs rclone, see crypt/run.sh"]
async fn every_length_of_a_name_is_the_same() {
    for way in &WAYS[..2] {
        let (rclone, server) = (Rclone::new(way), TestServer::empty().unwrap());
        let storage = open(&server, way);
        let mut expected = Expected::default();
        let lengths = (1..=143).map(|length| {
            File(format!("/{}", "aB3 ü-".repeat(24).chars().take(length).collect::<String>()), length, 1)
        });
        let fits = |step: &Step| matches!(step, File(path, ..) if path.len() <= 144 && !path.ends_with(' '));
        // The last one is nothing but a time. If the names are not encrypted, rclone itself cannot always read that.
        let more = ["/AB", "/ab", "/-v2001-02-03-040506-123"].map(|path| File(path.to_owned(), 5, 2));
        let steps: Vec<_> = lengths.filter(fits).chain(more).collect();
        expected.take(&steps);
        mountli(&storage, &steps).await;
        to_disk(&server, &rclone.folder());
        assert_eq!(rclone.seen(), expected.lines());
        let long = format!("/{}", "n".repeat(144));
        let answer = storage.replace(&long, &Expect::Absent, &Source::bytes("x"), &Progress::default()).await;
        assert!(matches!(answer, Err(Error::Refused(_))));
    }
}

/// The same steps without rclone, on every system.
#[tokio::test(flavor = "multi_thread")]
async fn two_devices_with_mountli_see_the_same() {
    for way in &WAYS {
        let (server, mut expected) = (TestServer::empty().unwrap(), Expected::default());
        let (storage, other) = (open(&server, way), open(&server, way));
        storage.create_vault().await.unwrap();
        for (steps, by) in [(first(), &storage), (second(), &other), (third(), &storage)] {
            expected.take(&steps);
            mountli(by, &steps).await;
            assert_eq!(seen(&storage).await, expected.lines(), "{:?}", way.options);
            assert_eq!(seen(&other).await, expected.lines(), "{:?}", way.options);
        }
    }
}
