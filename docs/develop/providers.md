# Write a provider

<Status is="planned" in="0.1">

The trait below is the design. It becomes final when WebDAV, SFTP and S3 have all been built with it.

</Status>

A provider connects Mountli to one kind of storage. [Apache OpenDAL](https://opendal.apache.org) does the talking for most of them. The trait above it says what Mountli needs, in particular what “save” means.

## The trait

```rust
pub trait Storage: Send + Sync {
    /// What this storage can do. Asked once, when a location is added, and tested, not believed.
    async fn abilities(&self) -> Result<Abilities>;

    /// One folder, in pages. Never opens a file.
    async fn list(&self, folder: &Path, after: Option<Page>) -> Result<Listing>;

    /// A part of a file, as a stream.
    async fn read(&self, file: &Path, range: Range<u64>, version: Option<&Mark>) -> Result<Stream>;

    /// Puts a new version in the place of the one with this mark, completely or not at all.
    /// `Expect::Absent` creates a file that must not exist yet.
    async fn replace(&self, file: &Path, expect: Expect, content: Source) -> Result<Mark>;

    async fn rename(&self, from: &Path, to: &Path) -> Result<()>;
    async fn delete(&self, path: &Path, expect: &Mark) -> Result<()>;
    async fn create_folder(&self, folder: &Path) -> Result<()>;

    /// What has changed since the last question, if the storage can say so.
    async fn changes(&self, since: Option<&Cursor>) -> Result<Changes>;
}
```

A **mark** is whatever the storage uses to tell two versions apart: an ETag, a revision, or size and time together. The engine stores and compares it, but never looks inside.

## What an error has to say

The engine reacts to the kind of an error, not to its text:

| Kind | The engine then |
|---|---|
| `Changed` | Treats it as a conflict |
| `Absent` | Believes that the file is gone |
| `Unreachable`, `Busy` | Tries again later |
| `Login` | Stops, and asks for a new login |
| `Refused` | Shows the reason, and tries again only when you say so |
| `Full` | Says that the storage has no space |

Mapping everything unknown to `Absent` is the worst possible mistake, because the engine would delete local files. When in doubt, use `Unreachable`.

## The tests

`tests/storage` contains one set of tests for all providers. A provider is offered to people when it passes all of them against a real server:

- Create, read, replace, rename, move and delete, for files and folders
- Replace a file that somebody else has just changed. It must fail with `Changed`, or the abilities must say that there is only a look right before.
- Interrupt a transfer at the beginning, in the middle, and before the last byte. The old file must be complete.
- Files with 0 bytes, 1 byte, and more than 5 GB. A folder with 20,000 entries.
- Names with spaces, accents in both Unicode forms, emoji, `#`, `%`, a leading dot, and 255 bytes
- A name that differs only in upper and lower case
- A wrong login, a server that is gone, a full disk

A test that is skipped counts as failed. If a storage really cannot do something, its abilities say so, and the test checks that instead.

## Adding one

1. [Open an issue](https://github.com/eliasthecactus/mountli/issues) first. There may be a reason why it is missing.
2. Add the provider to `crates/storage`, and a server for it to the test containers. Without a server that anybody can start, a provider cannot be kept working.
3. Add a page here, under **Your storage**.
