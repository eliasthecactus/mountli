# Architecture

One engine sits in the middle and holds everything that could lose data. Thin adapters connect it to each system, and providers connect it to each storage. Neither knows about the other.

<Architecture />

## The line that matters

An adapter answers the questions of its system with five calls to the engine: **list, read, write, delete, what changed**. It decides nothing. When Explorer and Finder behave differently, it is because the systems differ, never because Mountli has two opinions.

This makes the engine testable without any system. A test can stop it after every single step of a save, on every computer, in milliseconds.

## Where the engine runs

| | Process | Why |
|---|---|---|
| Windows, Linux | A small agent that starts at login | The window can be closed or crash, and your folders stay |
| Mac, iPhone, iPad | Inside the File Provider extension | The system starts and stops it, so there is nothing to look after |
| Android | The process of the app | Android starts it when an app asks for a file |
| Web client | The agent, started with `mountli serve` | One program for everything without a window |

**One writer.** Only the process that holds the engine writes the database. Everybody else asks it. A lock on the data folder enforces this.

::: info Today
The agent and the extensions do not exist yet. The app and `mountli serve` each open the engine themselves, and the lock keeps them apart.
:::

## The folders

Folders marked “planned” appear when they have content. There are no empty shells in the repository.

```
crates/
  engine/       files, outbox, conflicts, settings, database
  web/          serves the interface to a browser
  cli/          the program `mountli`
  storage/      lists folders and reads files, WebDAV so far
  cloudfiles/   the folder on Windows
  fuse/         the folder on Linux
  ffi/          the bridge to Swift and Kotlin
  testserver/   a server with invented files that can disappear on request
  vault/        planned: logins, taken over from Postern
  crypt/        planned: the encryption format of rclone
apple/          File Provider for Mac and iPhone, in Swift
android/        the window and the documents provider for Android, in Kotlin
src-tauri/      the app: window, later tray and updates
src/            the interface, in React
tests/          the real interface, and the start of the app
docs/           this site
brand/          the icon, `icon.svg` is the source of all others
```

## How the parts talk

- **Interface and engine:** one function, `call(name, parameters)`, which answers with JSON. In the app it goes through Tauri, in a browser over HTTP. [All calls](./calls)
- **Swift, Kotlin and engine:** [UniFFI](https://mozilla.github.io/uniffi-rs/) writes both sides from the Rust code, so they cannot drift apart.
- **Commands and agent:** a socket that belongs to your user, a named pipe on Windows.

## The database

One SQLite file per device. It holds what exists, which version is where, and the outbox. The content of files is next to it, or in the hands of the system on Mac, iPhone and Windows.

- `synchronous = FULL`: what was confirmed survives a power cut.
- Changes to the structure are numbered steps. Each one happens completely or not at all, and a published step is never edited.
- Data from a newer version is refused, not guessed at.

## What it is made of

| | |
|---|---|
| Engine | Rust 2024, Tokio, SQLite through rusqlite |
| Storage | [Apache OpenDAL](https://opendal.apache.org) under a trait of our own |
| App | [Tauri 2](https://tauri.app) on all six systems |
| Interface | React 19, TypeScript, Vite, Zustand, Lucide, and hand-written CSS |
| Web client | axum |
| Quality | cargo test, Vitest, Playwright, axe, Biome, clippy |
| Documentation | VitePress |

Most of this is shared with [Postern](https://github.com/eliasthecactus/postern), so fixes and habits carry over. Why each part was chosen is under [Decisions](/project/decisions).
