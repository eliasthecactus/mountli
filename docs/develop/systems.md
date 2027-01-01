# Connect a system

<Status is="works">

Folders you can write to are built for all five systems. What was tried on each one stands [at the end of this page](#results).

</Status>

An adapter translates between a system and the engine. It keeps no state of its own and makes no decisions. If you feel the need for an `if` about files in an adapter, it belongs into `crates/files`.

## Mac and iPhone: File Provider

A replicated extension (`NSFileProviderReplicatedExtension`) in Swift, almost the same for both. The difference is [where the files are worked with](/project/decisions#on-the-mac-the-app-works-with-the-files-on-the-iphone-the-extension-does): on a Mac in the app, which the extension asks over a socket, and on an iPhone in the extension itself.

| The system asks | The answer |
|---|---|
| `enumerator(for:)` | What is in a folder, and what has changed since a mark |
| `fetchContents` | The content, written to a file that the system takes over |
| `createItem`, `modifyItem` | Noted in the outbox. On an iPhone, the answer waits up to 20 seconds for the server, because iOS ends the extension soon after it. |
| `deleteItem` | Noted in the outbox |

- **Memory:** about 20 MB on the iPhone for everything. No file and no listing may be in memory as a whole. The simulator does not enforce the limit, so this has to be looked at on a real device.
- **Identity:** the system wants an identifier that survives renaming. The engine gives every file a number of its own.
- **Without a network, iPhone:** changes are noted and wait. iOS lets the extension sleep, so they are sent the next time somebody opens Files or Mountli.
- **Asking the extension:** the iPhone app asks its extension over `NSFileProviderServicing`. Each question needs a connection of its own. iOS puts the extension to sleep about five seconds after the last question, and a question over an old connection waits forever.
- **Parts of a file:** macOS can ask for a range of a file (`NSFileProviderPartialContentFetching`, from macOS 12.3). iOS has no such question and always fetches the whole file before it opens. Only Mountli’s own app could play a film on the iPhone while it arrives.
- **Consent:** both systems ask the person first. Until they allow the extension, macOS does not start it, and every look into the folder ends with “Operation timed out”. On a Mac, one permission is enough for several locations. On an iPhone, each new location is switched off until somebody opens **Files**, taps **Browse** and the location, and chooses **Turn On**. Mountli shows this as a hint.
- **Pieces on the Mac:** macOS asks for 1 MB and rests for more than half a second after each piece, so 1 GB would take over ten minutes. `apple/Files/Ahead.swift` therefore gives a program that reads from front to back more each time, up to 256 MB, as long as the pieces arrive quickly.
- **Local copies on the Mac:** an entry has to say that its copy may be removed (`contentPolicy`). Otherwise macOS keeps every copy of a file that can only be read, and the disk fills up.
- **One file:** the engine has to be linked into the extension. A library next to it works in the simulator and nowhere else. `scripts/apple.sh` checks this.
- **Simulator:** it refuses entries that can only be read, and the folder stays empty. `apple/Files/Folders.swift` therefore allows writing there, and only there.
- **Locks:** iOS ends a process that is put to sleep while it holds a lock on a file in a shared folder. So the database is in the folder of the extension, where no other process gets to.
- **Signing:** the app and the extension share a folder, an app group. On a Mac, a name for this folder that begins with the number of the team works without a profile from Apple, tried with an “Apple Development” certificate. Whether the same is true for a “Developer ID”, which a download needs, is [reported differently](https://developer.apple.com/forums/thread/773094) and not tried yet.

## Windows: Cloud Files

In Rust with the `cloud-filter` crate. It will run in the agent. Until that exists, `mountli mount` holds the folder.

- The folder is registered with `CfRegisterSyncRoot`. Files are placeholders until somebody opens them.
- **Whole files:** a program gets the first byte of a file when all of it is here (the policy `Full`). So a film starts only when it is complete: 1 GB takes 7 seconds from this computer, and about 90 seconds with 100 Mbit/s. Windows has a second policy, `Progressive`, which hands over each part at once. But then copying with `CopyFileEx` ends with error 379, “not supported by the cloud sync provider”, and with it `copy`, `robocopy`, `Copy-Item` in PowerShell and most programs. Only Explorer, `xcopy /J` and `robocopy /J` can copy. A dozen ways to answer were tried on Windows Server 2025 (build 26100), and none helps reliably. Copying is more important, so Mountli uses `Full`.
- **Ended by force:** this is the second reason against `Progressive`. There, Windows asks for the next part before it lets go of the thread that brought the last one. If Mountli is ended in this moment, its process does not disappear, in the test for more than ten minutes, and blocks its folder and others. With `Full`, 120 of 120 processes disappeared at once.
- **Pieces:** Windows officially takes content in multiples of 4 KiB. Pieces of less than 1 MiB often fail, each time with another error. Mountli therefore never hands over less, except when the whole file is smaller.
- **Time:** Windows gives up when nothing arrives for a minute. Every piece starts this minute again.
- **Space:** a file that was read stays on the disk. Mountli does not remove it yet.
- Windows tells about changes afterwards, not before. The engine therefore looks at the file itself when it adds it to the outbox.
- For now, Windows asks for the content of a folder once and keeps it. Changes from elsewhere come with the engine.
- For now, a file that is copied into the folder stays on this computer. It works like any other file there, and the server never gets it.
- Names that Windows does not allow are left out for now, with a warning in the log. They will get [a replacement character](/systems/#where-systems-differ).
- The sign in Explorer follows the state of the entry: in sync only when the outbox is empty for this file.

## Linux: FUSE 3

In Rust with the `fuser` crate, without rights of an administrator.

- Here, Mountli keeps the local copies itself, within a limit.
- Programs save in different ways. Many write a second file and rename it over the first. The engine must see one new version there, not a new file and a deletion.
- `fsync` returns when the change is safe on this device. It does not wait for the server, otherwise every editor would freeze without a network.
- When Mountli is ended by force, Linux leaves a broken mount behind. The next start recognises and removes it.
- A read that fails is asked again by the system. After an error, the storage therefore answers “not reachable” at once for three seconds. Otherwise a program would wait twice as long.

## Android: documents provider

In Kotlin, with the engine in the process of the app.

- `openDocument` returns a proxy (`StorageManager.openProxyFileDescriptor`), so a file is read piece by piece.
- Uploads are a job of the system (`WorkManager`), which survives when the app is closed.
- Nothing from Google Play Services is used.
- **Open:** the check of certificates (`rustls-platform-verifier`) needs the context of the app before the first connection with HTTPS, and a small part in Kotlin. Without them the process ends. The proof uses HTTP and does not touch this.

## Proving a mount

An adapter counts as proven when all of this works with a server from the test containers:

1. The folder appears with 1,000 entries, without a visible wait.
2. A file of 1 GB is copied out, and its checksum is right.
3. A file is opened in the middle, without fetching what comes before.
4. The server disappears during a transfer. The program gets an error within a minute and does not hang.
5. Mountli is ended during a transfer. The system stays usable, and the folder comes back.
6. On the iPhone: the memory stays clearly under 20 MB during all of this.

### Results

As of 1 January 2027, with `mountli-testserver` on the same computer. The times therefore say something about Mountli and nothing about a network.

| | Linux | iPhone, simulator | Mac | Windows | Android |
|---|---|---|---|---|---|
| 1. 1,000 entries | 0.09 s | Mountli at once, iOS shows them after about 2 s | 1.6 s the first time | 0.2 to 1.3 s, once 3.3 s | 0.05 s |
| 2. 1 GB, right checksum | 0.7 s | yes | 5 s copied, 7 s read in pieces | 9 to 20 s, with Explorer 9 to 30 s | 38 to 50 s |
| 3. The middle of a file | one request of 1 MB | not possible on iOS | one request of 16 kB | not possible, the whole file comes first: 6 to 12 s for 1 GB | one request of a part |
| 4. The server disappears | error after 30 s | “Waiting…”, continues by itself when the server is back | error after 46 s, the folder stays usable | error after 30 s, the folder stays usable | error after 30 s, and writing goes on |
| 5. Mountli is ended | error at once, folder comes back | iOS starts it again and fetches the file completely | macOS starts it again, the program notices nothing | error at once, folder comes back and continues where it stopped | Android starts it again |
| 6. Memory | | 8.3 MB at most | 6.1 MB at most | | |

What is open, and why:

- **Mac:** proven with a certificate for development. Whether it also works in a download outside the App Store needs a “Developer ID”.
- **Windows:** proven on Windows Server 2025 on GitHub, again with every pull request. The test allows 2 seconds for the folder with 1,000 entries. One machine of 19 needed 3.3 seconds, so this test can fail now and then. Mountli has its answer after 10 milliseconds, the rest is Windows writing the entries on the disk. Nobody has looked at it in Explorer on an ordinary Windows 11 yet.
- **Android:** proven in emulators with Android 8 and 15 on GitHub, again with every pull request. Nobody has used it on a real phone yet.
- **iPhone:** the simulator does not enforce the limit for memory. The number has to be confirmed on a real device.

### Try it yourself

```bash
cargo run --release -p mountli-testserver
```

The server offers a film of 1 GB, a folder with 1,000 files and some awkward names, all invented. `POST /control/silent` makes it disappear, `POST /control/back` brings it back.

| | |
|---|---|
| Linux, Windows | `cargo test -p mountli --test mount` |
| iPhone | `scripts/apple.sh phone`, then install the app “Mountli Proof” in the simulator |
| Mac | `MOUNTLI_TEAM=<your team> scripts/apple.sh mac`, then start it with `show http://127.0.0.1:8718` |
| Android | `scripts/android.sh aarch64`, then `scripts/android-proof.sh` with a running emulator |
