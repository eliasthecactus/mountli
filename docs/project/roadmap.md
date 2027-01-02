# Roadmap

Mountli is being built from scratch, with the riskiest parts first. Each step ends with something you can try, and the next one starts when its condition is met.

There are no dates here. This is a project made in spare time, and a missed date helps nobody. What works today, feature by feature, is under [What Mountli can do](/guide/features).

## 1. Foundation <Badge type="info" text="done" />

A new repository with the engine, the interface in its final look, the local web server, this documentation and tests on every system.

**Done when** the empty app builds and starts on Mac, Windows and Linux, and builds for iPhone and Android.

## 2. Prove the five mounts <Badge type="info" text="almost done" />

One folder from a test server, in Finder, in the Files app, in Explorer, on Linux and on Android. This is where the project could fail, so it came before everything that depends on it.

**Done when** each of them opens a file of 1 GB, and a real iPhone stays clearly under 20 MB of memory. The first part is done, and the real iPhone is still missing. [How far they are](/develop/systems#results)

## 3. Engine and safe saving <Badge type="tip" text="now" />

Files, local copies, outbox, conflicts and the vault for logins. Folders on all five systems can be written to. WebDAV, SFTP, network shares (SMB), FTP, S3, Azure, Google Cloud Storage, Swift, Seafile, Koofr and pCloud, and adding them in the app. Signing in with the browser, also for Dropbox, Google Drive and OneDrive. A sign in the menu bar or tray, and a start at login.

**Done when** the tests for storage, for pulled plugs and for two devices pass, on every pull request. [How a save works](/develop/saving)

## Release 0.1: computers

Mac, Windows and Linux.

- **Keep on this device** and **Free up space** in the menu of Finder and Explorer, and the signs of OneDrive there
- Signed updates

**Done when** it has been used for real files on a Mac, and runs on fresh installations of Windows and Linux.

## Release 0.2: phones

iPhone and iPad through TestFlight, Android as a download.

- Uploads that continue when nobody has the app open. Done for Android. For [the iPhone](/systems/iphone#in-the-background), it is written and waits for a real one.
- Only over Wi-Fi, for each location. Done, and for computers as well.
- Photos of the phone to a location, if you want that. Done for [Android](/systems/android#photos-of-the-phone). For [the iPhone](/systems/iphone#photos-of-the-phone), it works in the simulator and waits for a real one.

**Done when** a photo saved in the Files app survives flight mode and a restart.

## Release 0.3: the web client

Your files in a browser, served by a NAS or home server: password, HTTPS, upload and preview. This is built already, see [Files in a browser](/web-client/). With the release come the container image and single programs for Linux to download.

**Done when** it has passed security tests of its own, and is used from another device.

## Release 0.4: cloud accounts

OneDrive, Google Drive and Dropbox already work with [an app of your own](/storage/cloud-accounts#an-app-of-your-own). With this release they are registered by Mountli, so that nobody needs that any more. SharePoint has joined them. Google Docs and Sheets already open in the browser.

**Done when** they pass the same tests as the others, with real accounts.

## Release 0.5: encrypted folders

A password on a folder, and the server only sees gibberish. Two formats that exist already, so that your files never depend on Mountli: Cryptomator and rclone crypt. [How far it is](/storage/encrypted)

- Vaults of Cryptomator: open, change and create them. Done.
- Both on the iPhone, where a program for files gets very little memory. Done in the simulator, a real iPhone still has to show it.
- Folders of rclone crypt: open, change and create them. Done.

**Done when** both programs can read what Mountli has written, and the other way round.

## Release 0.6: working together

- **File locks:** Office shows that somebody else has a document open, where the server knows locks (WebDAV, Nextcloud). Done.
- **Earlier versions** of a file also for OneDrive, Google Drive and Dropbox. Done.
- **Trash** of the server, to get back what was deleted. Done for Nextcloud, Google Drive and Dropbox.
- **Changes at once** instead of every few seconds, where the server can tell (Nextcloud, network shares, OneDrive, Dropbox, Google Drive). Done.

**Done when** two people have worked on the same folder for a week, and nobody has lost or overwritten anything.

## Release 0.7: more control

- A schedule for the speed limits. Done.
- Folders and patterns that are never uploaded. Done.
- A location that is always there completely, as a second copy. Done. What is deleted on the server also goes from this copy, so it is no backup.
- Several computers with the same locations, through a file that you move yourself. Done.
- German, French and Italian. Done. This documentation stays English.

## Release 0.8: more storage

In the order in which people ask for it: Proton Drive, Mega, Box, Jottacloud, IPFS. A folder of this computer is done. [Say what you need](https://github.com/eliasthecactus/mountli/issues)

## Release 1.0

App Store and Google Play, everything that testers have found, and the promise that data and vault stay readable.

**Done when** no known problem can cost data.

## Not planned

- An account at Mountli, or a server in between
- Keeping two folders equal in both directions
- Links for sharing and comments, because the website of your storage does that better
- Statistics about you, advertising, or a paid version
