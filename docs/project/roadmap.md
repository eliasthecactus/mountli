# Roadmap

Mountli is being built from scratch, with the riskiest parts first. Each step ends with something you can try, and the next one starts when its condition is met.

There are no dates here. This is a project made in spare time, and a missed date helps nobody.

## 1. Foundation <Badge type="info" text="done" />

A new repository with the engine, the interface in its final look, the local web server, this documentation and tests on every system.

**Done when** the empty app builds and starts on Mac, Windows and Linux, and builds for iPhone and Android.

## 2. Prove the five mounts <Badge type="tip" text="now" />

One read-only folder from a test server, in Finder, in the Files app, in Explorer, on Linux and on Android. No nice interface yet. This is where the project could fail, so it comes before everything that depends on it.

**Done when** each of them opens a file of 1 GB, and a real iPhone stays clearly under 20 MB of memory. [All conditions](/develop/systems#proving-a-mount) and [how far they are met](/develop/systems#results)

## 3. Engine and safe saving

Files, outbox, conflicts and the vault, with WebDAV, SFTP and S3. Usable from the command line, and in a browser on the same computer.

**Done when** the tests for providers, for pulled plugs and for two devices pass. [How a save works](/develop/saving)

## Release 0.1: computers

Mac, Windows and Linux, with adding a location, the sign in the menu bar or tray, import from rclone, and signed updates.

**Done when** it has been used for real files on a Mac, and runs on fresh installations of Windows and Linux.

## Release 0.2: phones

iPhone and iPad through TestFlight, Android as a download.

**Done when** a photo saved in the Files app survives flight mode and a restart.

## Release 0.3: the web client

Your files in a browser, served by a NAS or home server: password, HTTPS, upload and preview, with a container image. [What it will be](/web-client/)

**Done when** it has passed security tests of its own, and is used from another device.

## Release 0.4: cloud accounts

OneDrive, Google Drive, Dropbox and encrypted folders.

**Done when** they pass the same tests as the first three, with real accounts.

## Release 1.0

App Store and Google Play, everything that testers have found, and the promise that data and vault stay readable.

**Done when** no known problem can cost data.

## Not planned

- An account at Mountli, or a server in between
- Keeping two folders equal in both directions
- Links for sharing and comments, because the website of your storage does that better
- Statistics about you, advertising, or a paid version
