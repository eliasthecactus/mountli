# What Mountli can do

An honest list. **Yes** means that it is built and has tests that run with every change. **Partly** says what is missing. A number is the release that brings it, see the [roadmap](/project/roadmap).

There is no finished download yet, so today you [build Mountli yourself](./try-it).

## Folders

| | Mac | Windows | Linux | iPhone, iPad | Android |
|---|---|---|---|---|---|
| Your files in the file manager of the system | Yes | Yes | Yes | Yes, in the simulator | Yes, in the emulator |
| Open, change, rename, move and delete | Yes | Yes | Yes | Yes | Yes |
| Open a big file in the middle | Yes | No, [a limit of Windows](/develop/systems#windows-cloud-files) | Yes | No, a limit of iOS | Yes |
| Signs for the state of a file | Yes | Yes | In the window | Yes | In the window |
| No driver, no administrator | Yes | Yes | FUSE 3, usually there | Yes | Yes |

## Working without a network

| | |
|---|---|
| Files come when you open them, and stay as local copies | Yes |
| A limit for local copies, and the oldest ones make room | Yes, where Mountli has the copies itself. On Mac, iPhone and Windows, the system decides |
| **Keep on this device**, for files and whole folders | Yes, except on iPhone, where Apple does not allow it |
| [Everything on this device](./control#everything-on-this-device), as a second copy | Yes, except on iPhone |
| **Free up space** for one file | Yes |
| Changes wait in an outbox, also through a crash or a restart | Yes |
| New folders, moves and deletions without a network | Yes |
| Folders you have looked into are there without a network | Yes |

## Keeping files safe

| | |
|---|---|
| A save is done when the server has confirmed it | Yes |
| The old version stays complete until the new one is | Yes |
| [Two versions](./conflicts) when a file was changed in two places | Yes |
| A notice of the system when a file was changed in two places, or when something needs you | In the app on a computer. Nobody has seen it on a real screen yet |
| More than 50 deletions at once wait for your yes | Yes |
| A folder that is suddenly empty is a fault, not a deletion | Yes |
| Read-only locations | Yes |
| A stored login is never sent to another server | Yes |
| [Changes of others appear by themselves](./changes) in Finder and Explorer | Yes. Within seconds for Nextcloud, network shares and Dropbox, and up to 40 seconds for others |
| [Locks for open documents](./locks), so that others see who has one open | Yes, for WebDAV and Nextcloud, if the server knows locks. On Windows, others see yours, and you get a notice about theirs |
| [Earlier versions](./versions) of a file | Yes, for Nextcloud, S3, Google Cloud Storage, OneDrive, Google Drive and Dropbox |
| [Trash](./trash) of the server, to get back what was deleted | Yes, for Nextcloud, Google Drive and Dropbox |
| [Encrypted folders](/storage/encrypted) in the format of Cryptomator | Yes, on the iPhone only tried in the simulator |
| Encrypted folders in the [format of rclone crypt](/storage/encrypted#the-format-of-rclone) | Yes, on the iPhone only tried in the simulator |

## Storage

Nextcloud, WebDAV, SFTP, network shares (SMB), FTP, S3, Azure and Google Cloud Storage are tried with real servers on every change. Swift, Seafile, Koofr, pCloud, Dropbox, Google Drive, OneDrive and SharePoint are built, and nobody has used them with a real account yet. The form for a new location knows more than 30 services by name. [All of them](/storage/)

## Around it

| | |
|---|---|
| Logins encrypted, with the key in the safe of your system | Yes, on Android the key is a file in the private folder of the app |
| Signing in with the browser, for Nextcloud, Dropbox, Google Drive and OneDrive | Yes, on a computer |
| [Take over](./switch) bookmarks from Mountain Duck and Cyberduck, and an `rclone.conf` | Yes |
| [Command line](./command-line) for servers without a screen | Yes |
| A sign in the menu bar or tray, and a start at login | Yes |
| Searching for files and folders by their name, in the app and in a browser | Yes, in folders that were opened before |
| How much room the server has | Yes, for Nextcloud and WebDAV, SFTP and network shares, if the server says it |
| [Your files in a browser](/web-client/), from any device | Yes, with a password and HTTPS. A container image to download comes with 0.3 |
| Light and dark | Yes |
| [English, German, French and Italian](./control#the-language) | Yes. The command line and this documentation are English |
| A limit for the speed of uploads and downloads, always or [at certain times](./control#a-limit-for-the-speed-and-when) | Yes, except on iPhone |
| [Saving mobile data](./control#saving-mobile-data): changes wait for Wi-Fi or a cable | Yes |
| Photos and videos of the phone go to a location by themselves | [Android](/systems/android#photos-of-the-phone), and [iPhone](/systems/iphone#photos-of-the-phone) while Mountli is open or iOS wakes it up |
| [Names that are never uploaded](./control#names-that-are-never-uploaded) | Yes |
| [All locations in a file](./control#another-computer) for another computer, with or without the logins | Yes |
| Updates that install themselves | 0.1 |
| Statistics, accounts, advertising | Never |

## Compared with others

[Mountain Duck](https://mountainduck.io) and [rclone](https://rclone.org/commands/rclone_mount/) are good programs, and they can do more today. Mountli exists because of three differences:

- **It is the same on phones.** Your NAS in the Files app of an iPhone works like the one in Finder.
- **A save never fails in silence.** The outbox, the check before replacing and the second question afterwards are the core, not an option.
- **It is free and completely open.** There is no licence key, and no part that you cannot read.

What Mountain Duck has and Mountli does not have: a drive letter on Windows. [`subst`](/systems/windows#what-to-know) gives you one.
