# Changelog

What is new for people who use Mountli. The format follows [Keep a Changelog](https://keepachangelog.com/), the numbers follow [Semantic Versioning](https://semver.org).

## Unreleased

Mountli starts again from scratch, for computers, phones and browsers. There is no finished download yet.

- **Your storage as ordinary folders**, in Finder, Explorer, the Files app of iPhone and iPad, the file picker of Android, and under `~/Mountli` on Linux.
- **Nextcloud, WebDAV, SFTP, network shares (SMB), FTP, S3, Azure and Google Cloud Storage**, tried with real servers on every change. Swift, Seafile, Koofr, pCloud, Dropbox, Google Drive, OneDrive and SharePoint are built, and nobody has used them with a real account yet.
- **Files come when you open them** and stay as local copies, within a limit that you set. **Keep on this device** is for files and folders that you always need.
- **Changes never get lost in silence.** They wait on your device until the server has confirmed them, also without a network, through a crash and through a restart. If a file was changed in two places, both versions stay.
- **Encrypted folders** in the formats of Cryptomator and rclone crypt can be opened, changed and created, over every kind of storage.
- **Locks for open documents** of Office and LibreOffice, for WebDAV and Nextcloud: others see who has a document open, and you see it from them.
- **Changes of others within seconds** in Finder and Explorer: Nextcloud, network shares and Dropbox say at once that something has changed, and Google Drive and OneDrive get one short question instead of many.
- **A folder of this computer** as a location, for a disk that you plug in and for encrypted folders that another program keeps in step.
- **Google Docs, Sheets and Slides** are shown next to your files and open in the browser.
- **Earlier versions** of a file come back with one click, for Nextcloud, S3, Google Cloud Storage, OneDrive, Google Drive and Dropbox.
- **The trash of the server** in the app and in the browser: what was deleted comes back to where it was, for Nextcloud, Google Drive and Dropbox. Nothing is ever replaced.
- **A search** for the names of files and folders, in the app, in a browser and on Android.
- **Signing in with the browser** for Nextcloud, Dropbox, Google Drive, OneDrive and SharePoint.
- **A limit for the speed** of uploads and downloads, for all locations together.
- **More control:** names that are never uploaded, a second copy of everything in a location, limits for the speed only at certain times, all locations in one file for another computer, and changes that wait for Wi-Fi so that mobile data is saved.
- **Phones send by themselves** what is left, also when nobody has Mountli open. On the iPhone, this has not been tried on a real one.
- **Photos and videos of a phone** go to a location by themselves, sorted by month, and nothing is ever deleted. On the iPhone, this happens while Mountli is open or when iOS wakes it up.
- **German, French and Italian** next to English.
- **Your files in a browser**, from a NAS or home server: look, download, upload, rename, move and delete, with a password, HTTPS and a list of who is signed in. Mountli does not start for other devices without protection.
- **Switching is easy:** Mountli takes over bookmarks from Mountain Duck and Cyberduck, and an `rclone.conf` with its encrypted folders.
- **Logins are encrypted**, and the key is in the safe of your system.
- A sign in the menu bar or tray, and a start when you log in.
- `mountli` on the command line, for servers without a screen: `add`, `remove`, `export`, `import`, `status`, `run`, `serve` and `password`.
- A new documentation and a new icon: a big and a little mountain.

The releases `v0.1.0-dev.1` and `v0.1.0-dev.2` belong to the first Mountli, an app for Apple devices only. It is no longer developed.
