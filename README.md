<div align="center">

<img src="docs/public/icon.png" width="96" alt="">

# Mountli

**Your servers and cloud storage as ordinary folders.**

On Mac, Windows, Linux, iPhone, iPad and Android, and in any browser.<br>
Free and open source, without an account and without a server in between.

[Documentation](https://eliasthecactus.github.io/mountli/) · [Roadmap](https://eliasthecactus.github.io/mountli/project/roadmap) · [What is new](CHANGELOG.md)

[![CI](https://github.com/eliasthecactus/mountli/actions/workflows/ci.yml/badge.svg)](https://github.com/eliasthecactus/mountli/actions/workflows/ci.yml)
[![License](https://img.shields.io/github/license/eliasthecactus/mountli?color=555)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screens/computer-dark.webp">
  <img src="docs/public/screens/computer-light.webp" alt="Mountli with four made-up locations">
</picture>

</div>

> [!IMPORTANT]
> **Mountli is being rebuilt from scratch, and there is no finished download yet.** Most of it works and is tested, and [this list](https://eliasthecactus.github.io/mountli/guide/features) says honestly what does not. Please do not trust it with files that exist nowhere else. The releases on GitHub belong to the first Mountli, which is no longer developed.

## What it does

- **Show your storage where your files already are**: in Finder, Explorer, the Files app and every program that opens files. There is no driver to install.
- **Fetch files when you open them.** A folder with a terabyte takes almost no room.
- **Never lose a save.** A change waits in an outbox on your device until the server has confirmed it. It survives a crash and a week without network.
- **Never overwrite in silence.** When a file changed in two places, you get both versions.
- **Work with what you have**: Nextcloud and WebDAV, SFTP, network shares (SMB), FTP, S3, Azure, Google Cloud Storage and more. OneDrive, Google Drive and Dropbox are built, and still need testers.
- **Open in a browser**, served by your own NAS or home server, for devices where you cannot install anything.

| | Release |
|---|---|
| Mac, Windows, Linux | 0.1 |
| iPhone, iPad, Android | 0.2 |
| Web client | 0.3 |
| Cloud accounts | 0.4 |
| Encrypted folders | 0.5 |

[What has to be true before each of them](https://eliasthecactus.github.io/mountli/project/roadmap)

## Look at it today

You need [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 24.

```bash
npm ci
npm run build
cargo run -p mountli -- serve --examples
```

This prints an address that opens Mountli in your browser, with made-up locations. For the app itself, run `npm run tauri dev`. It needs [a few packages more](https://eliasthecactus.github.io/mountli/develop/start#the-app).

## How it is built

One engine in Rust holds everything that could lose data. Thin adapters connect it to each system, and providers to each storage. The interface is written once, in React, and runs in the app through [Tauri](https://tauri.app) and in a browser.

[Architecture](https://eliasthecactus.github.io/mountli/develop/architecture) · [How a save works](https://eliasthecactus.github.io/mountli/develop/saving) · [Why it is built this way](https://eliasthecactus.github.io/mountli/project/decisions)

## Help

Try it and say what is unclear, or [write code](CONTRIBUTING.md). Found a security problem? Please [report it privately](https://github.com/eliasthecactus/mountli/security/advisories/new).

[MIT](LICENSE). Mountli is not connected to any of the storage services named here.
