# Start here

Mountli is an engine in Rust with an interface in React. You can work on most of it with one computer of any kind.

## What you need

- [Rust](https://rustup.rs). `rust-toolchain.toml` picks the version, and `rustup` installs it on the first build.
- [Node.js](https://nodejs.org) 24 or newer
- A C compiler, for SQLite. On a Mac, `xcode-select --install`. On Windows, the Build Tools for Visual Studio with C++.

```bash
git clone https://github.com/eliasthecactus/mountli
cd mountli
npm ci
npm run build
cargo test
```

`npm run build` comes first, because the interface becomes part of the program.

## The interface in a browser

This is the fastest way to work. Changes to the interface appear at once, with the real engine behind it.

```bash
npm run web -- --examples
```

Leave out `--examples` to start with an empty device.

## The app

On Linux, `scripts/linux-packages.sh` installs what Debian and Ubuntu need. For other distributions, see [Tauri’s list](https://tauri.app/start/prerequisites/). A Mac and Windows need nothing more.

```bash
npm run tauri dev
npm run tauri build
```

## On a Mac {#on-a-mac}

The commands above start the window. For your folders in Finder, the app needs its extension, and macOS only loads one that is signed. You need [XcodeGen](https://github.com/yonaskolb/XcodeGen) and a certificate named “Apple Development”, which Xcode makes for every Apple Account, free of charge:

```bash
npm run icons
MOUNTLI_TEAM=<the ID of your team> scripts/apple.sh mac --debug
```

The last line says where the app is. Start it, add a location, and [allow it once](/systems/mac#the-first-time).

## On an iPhone

You need a Mac with Xcode, [CocoaPods](https://cocoapods.org), [XcodeGen](https://github.com/yonaskolb/XcodeGen) and the Rust targets:

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
npm run icons
scripts/apple.sh app
```

This builds Mountli for the simulator, together with the part for the Files app. Tauri wants a simulator with the same version as Xcode. If it says that one is missing, install it in the settings of Xcode under **Components**.

`npm run tauri ios dev` is quicker while you work on the interface, and it has no part for the Files app before `scripts/apple.sh app` has run once. For a real iPhone, set `APPLE_DEVELOPMENT_TEAM` to the ID of your own team. Apple gives one to every Apple Account, free of charge.

## On Android

You need Android Studio with the SDK and the NDK, and the variables `ANDROID_HOME`, `NDK_HOME` and `JAVA_HOME`:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
scripts/android-app.sh
npm run icons
npm run tauri android dev
```

The script makes the project for Android and puts the window from `android/app` and the [documents provider](/systems/android) from `android/files` into it. Run it again after a change in `android/app` or `crates/ffi`.

## The icon

`brand/icon.svg` is the source. After a change, this draws all the others:

```bash
npm run icons -- --draw
```

## This documentation

```bash
npm --prefix docs ci
npm run docs:dev
```

Each page about something people can use begins with a sign that says whether it works. Change it in the same pull request that changes the program.

## Before you open a pull request

```bash
npm run check && npm test && npm run test:e2e
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

`npm run test:e2e` needs a browser once: `npx playwright install chromium`, and the program: `cargo build -p mountli`.

[CONTRIBUTING.md](https://github.com/eliasthecactus/mountli/blob/main/CONTRIBUTING.md) has the few rules there are.
