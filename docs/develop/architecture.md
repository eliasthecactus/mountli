# Architecture

One engine sits in the middle and holds everything that could lose data. Thin adapters connect it to each system, and providers connect it to each storage. Neither knows about the other.

<Architecture />

## The line that matters

An adapter answers the questions of its system with a few calls to the engine: **list, read, write, rename, delete, what changed**. It decides nothing. When Explorer and Finder behave differently, it is because the systems differ, never because Mountli has two opinions.

This makes the engine testable without any system. A test can stop it in the middle of a save, on every computer, in milliseconds.

## Where the engine runs

| | Process | Why |
|---|---|---|
| Windows, Linux | The app, which stays in the tray when its window is closed | Your folders stay when the window is gone |
| Mac | The app. The File Provider extension is small and asks it over a socket | macOS ends extensions whenever it likes, and only one process may write the database |
| iPhone, iPad | The extension works with the files, the app with the list of locations | iOS starts the extension when somebody opens a folder, also without the app |
| Android | The process of the app | Android starts it when an app asks for a file |
| A server | `mountli run`, or `mountli serve` with the interface in a browser | One program without a window |

**One writer.** Only one process writes a database. A lock on the data folder enforces this, so the app and `mountli run` cannot use the same data at the same time.

## The folders

```
crates/
  engine/       locations, settings, logins, and the calls of the interface
  files/        what exists, local copies, outbox, conflicts
  storage/      the way to every server and cloud, and the formats of Cryptomator and rclone over all of them
  system/       shows the locations in the file manager of each system
  fuse/         the folder on Linux
  cloudfiles/   the folder on Windows
  apple/        the bridge to the extension for Finder and the Files app
  ffi/          the bridge to Kotlin
  web/          serves the interface to a browser
  cli/          the program `mountli`
  testserver/   a server with invented files that can disappear on request
apple/          the extension and the Mac and iPhone part of the app, in Swift
android/        the window and the documents provider, in Kotlin
src-tauri/      the app: window, tray, start at login
src/            the interface, in React
tests/          the real interface, and the start of the app
docs/           this site
brand/          the icon, `icon.svg` is the source of all others
```

Three of them have no window, no system and no opinion about the others: `storage` knows nothing about local copies, `files` knows nothing about Finder or Explorer, and `system` cannot delete anything by itself.

## How the parts talk

- **Interface and engine:** one function, `call(name, parameters)`, which answers with JSON. In the app it goes through Tauri, in a browser over HTTP. [All calls](./calls)
- **Swift, Kotlin and engine:** [UniFFI](https://mozilla.github.io/uniffi-rs/) writes both sides from the Rust code, so they cannot drift apart.
- **The Mac extension and the app:** a socket in the folder that only the two of them share.
- **The iPhone app and its extension:** the app writes the locations into the shared part of the keychain, and asks the extension how it is going.

## The databases

SQLite, one small file for locations and settings, and one for each location. The second one holds what exists, which version is where, and with that the outbox. The content of files is next to it, or in the hands of the system on Mac, iPhone and Windows.

- `synchronous = FULL`: what was confirmed survives a power cut.
- Changes to the structure are numbered steps. Each one happens completely or not at all, and a published step is never edited.
- Data from a newer version is refused, not guessed at.
- Logins are never in a database. They are in [the vault](/security#your-logins).

## What it is made of

| | |
|---|---|
| Engine | Rust 2024, Tokio, SQLite through rusqlite |
| Storage | [Apache OpenDAL](https://opendal.apache.org), russh for SFTP, suppaftp for FTP |
| App | [Tauri 2](https://tauri.app) on all six systems |
| Interface | React 19, TypeScript, Vite, Zustand, Lucide, and hand-written CSS |
| Web client | axum |
| Quality | cargo test, Vitest, Playwright, axe, Biome, clippy |
| Documentation | VitePress |

Most of this is shared with [Postern](https://github.com/eliasthecactus/postern), so fixes and habits carry over. Why each part was chosen is under [Decisions](/project/decisions).
