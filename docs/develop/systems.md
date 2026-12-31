# Connect a system

<Status is="planned">

The next step of the project proves all five mounts with a read-only folder. What turns out differently is corrected here.

</Status>

An adapter translates between a system and the engine. It keeps no state of its own and makes no decisions. If you feel the need for an `if` about files in an adapter, it belongs into the engine.

## Mac and iPhone: File Provider

A replicated extension (`NSFileProviderReplicatedExtension`) in Swift, almost the same for both. The engine runs inside it.

| The system asks | The engine answers |
|---|---|
| `enumerator(for:)` | `list`, and `changes` since a mark |
| `fetchContents` | `read`, written to a file that the system takes over |
| `createItem`, `modifyItem` | An entry in the outbox. The system gets its answer when the server has confirmed. |
| `deleteItem` | An entry in the outbox |

- **Memory:** about 20 MB on the iPhone for everything. No file and no listing may be in memory as a whole. A test on a real device watches this, because the simulator does not enforce the limit.
- **Identity:** the system wants an identifier that survives renaming. The engine gives every file a number of its own.
- **Locks:** iOS ends a process that is put to sleep while it holds a lock on a file in the shared folder. The engine has to let go of the database before that.
- **Signing:** the app and the extension share a folder, an app group. On a Mac, this needs a profile from Apple even outside the App Store. Whether a “Developer ID” is enough is [reported differently](https://developer.apple.com/forums/thread/773094), so it is tried first.

## Windows: Cloud Files

In Rust with the `cloud-filter` crate, or with the functions of Windows directly if the crate falls short. It runs in the agent.

- The folder is registered with `CfRegisterSyncRoot`. Files are placeholders until somebody opens them.
- Windows asks for a range of a file, not for all of it. `read` works the same way.
- Windows tells about changes afterwards, not before. The engine therefore looks at the file itself when it adds it to the outbox.
- The sign in Explorer follows the state of the entry: in sync only when the outbox is empty for this file.

## Linux: FUSE 3

In Rust with the `fuser` crate, in the agent, without rights of an administrator.

- Here, Mountli keeps the local copies itself, within a limit.
- Programs save in different ways. Many write a second file and rename it over the first. The engine must see one new version there, not a new file and a deletion.
- `fsync` returns when the change is safe on this device. It does not wait for the server, otherwise every editor would freeze without a network.
- When the agent ends, the folder must not stay behind as a broken mount.

## Android: documents provider

In Kotlin, with the engine in the process of the app.

- `openDocument` returns a proxy (`StorageManager.openProxyFileDescriptor`), so a file is read piece by piece.
- Uploads are a job of the system (`WorkManager`), which survives when the app is closed.
- Nothing from Google Play Services is used.

## Proving a mount

An adapter counts as proven when all of this works with a server from the test containers:

1. The folder appears with 1,000 entries, without a visible wait.
2. A file of 1 GB is copied out, and its checksum is right.
3. A file is opened in the middle, without fetching what comes before.
4. The server disappears during a transfer. The program gets an error within a minute and does not hang.
5. Mountli is ended during a transfer. The system stays usable, and the folder comes back.
6. On the iPhone: the memory stays clearly under 20 MB during all of this.
