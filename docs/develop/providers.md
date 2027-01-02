# Write a provider

<Status is="works">

This is how the providers in `crates/storage` work today. What each one can do is under [Your storage](/storage/).

</Status>

A provider connects Mountli to one kind of storage. [Apache OpenDAL](https://opendal.apache.org) does the talking for everything that uses HTTP. SFTP and FTP have code of their own, because how a file is replaced there decides whether it can get lost.

## What the engine asks

Everything goes through one type, `Storage`. Paths start with `/` and are written as people read them.

| | |
|---|---|
| `list(folder)` | Names, sizes, times and marks. Never opens a file. |
| `look(path, folder)` | The same for one file or folder |
| `stream(file, range, mark)` | A part of a file. With a mark, it fails if the file is another version by now. |
| `replace(file, expect, source, progress)` | Puts a new version in the place of the old one, completely or not at all |
| `rename(from, to, folder)` | Never replaces anything |
| `versions(file)`, `version(file, version)` | Earlier versions, and the content of one. Only where the server keeps them. |
| `trash()`, `recover(id)` | What was deleted and can come back, and putting it back. Only where the server has a trash. Never replaces anything, and answers with the new path. |
| `delete_file(file, mark)`, `delete_folder(folder)` | A file only if it is still the known version |
| `create_folder(folder)` | It is fine if the folder exists |
| `guard()` | Whether the server itself refuses to replace a newer file, or whether Mountli can only look right before |
| `moves_folders()` | Whether a folder moves in one step. In a bucket, every file has to move. |

A **mark** is whatever the storage uses to tell two versions apart: an ETag, a revision, or size and time together. The engine stores and compares it, and never looks inside.

`expect` is what must be on the server for a change to happen: `Absent`, or `Same(mark)`.

## How a file is replaced

There are two ways, and each provider takes the safest one that it has:

1. **In one request**, with a condition such as `If-Match`. The server decides. This is how S3, Azure, Google Cloud Storage, OneDrive and Dropbox work.
   Big files go to OneDrive, Google Drive and Dropbox in pieces. Dropbox decides when the last one is there. Microsoft only compares the version at the beginning, and Google never does, so Mountli looks again right before the last piece, which is smaller than 400 KB. Nobody sees the new file before that piece.
2. **Beside the old one.** The new version arrives under a hidden name that starts with `.mountli-`. When it is complete, it takes the place of the old one. This is how WebDAV, SFTP and FTP work.

A hidden file that a broken connection left behind is removed after two days.

## What an error has to say

The engine reacts to the kind of an error, not to its text:

| Kind | The engine then |
|---|---|
| `Changed`, `Exists` | Keeps both versions |
| `Absent` | Believes that the file is gone |
| `Unreachable` | Tries again later. Changes wait. |
| `Login`, `Fingerprint`, `Address` | Stops, and asks the person |
| `Refused`, `Full` | Shows the reason, and tries this file again after five minutes |
| `NoTrash`, `NoFolder` | Only from the trash. The server has none, or the old folder is gone. |
| `Here` | Something is wrong on this device. This says nothing about the server. |

Taking something unknown for `Absent` is the worst possible mistake, because the engine would delete local copies. When in doubt, use `Unreachable`.

## The tests

`crates/storage/tests/changes.rs` runs the same tests against every server that somebody can start: Apache and Nextcloud, OpenSSH, vsftpd and ProFTPD, three versions of Samba, RustFS and SeaweedFS for S3, Azurite, and an imitation of Google Cloud Storage. They cover:

- Creating, reading, replacing, renaming and deleting, for files and folders
- Replacing a file that somebody else has just changed. It must fail.
- Transfers that break in the middle. The old file must be complete.
- Empty files, and files that are sent in several parts
- Names with spaces, accents, `#`, `%` and other signs that need care
- A wrong login, and a server that is gone
- Twelve kinds of links that somebody else has put there. What they lead to must survive every deletion, also with versions of Samba that do not say what a link is.

```bash
crates/storage/tests/servers.sh          # SSH, FTP, WebDAV and Samba
crates/storage/tests/servers.sh all      # with the bigger ones, such as Nextcloud
crates/storage/tests/servers.sh stop     # removes the containers
```

This needs Docker, starts the servers and runs the tests. Without Docker, `cargo test -p mountli-storage --test webdav` and `--test changes` still try everything against the small WebDAV server of the project.

## Adding one

1. [Open an issue](https://github.com/eliasthecactus/mountli/issues) first. There may be a reason why it is missing.
2. If OpenDAL knows the service, add it to `Dal::new` in `crates/storage/src/dal.rs`, with its options and secrets. Say which mark can be trusted.
3. Add a server to `servers.sh`. If there is none that anybody can start, the documentation has to say that nobody has tried this provider for real.
4. Describe it for the form in `src/lib/providers.ts`. A service that speaks WebDAV or S3 only needs this step.
5. Add it to the page under [Your storage](/storage/).
