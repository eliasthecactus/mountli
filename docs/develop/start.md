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

## On an iPhone

You need a Mac with Xcode, [CocoaPods](https://cocoapods.org) and the Rust targets:

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
npm run tauri ios init
npm run icons
npm run tauri ios dev
```

The simulator needs no account. For a real iPhone, set `APPLE_DEVELOPMENT_TEAM` to the ID of your own team. Apple gives one to every Apple Account, free of charge.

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
