# Mac

<Status is="planned" in="0.1" />

Your locations appear in the sidebar of Finder under **Locations**, next to your disks. In Terminal they are under `~/Library/CloudStorage/`.

## How it works

Mountli brings a [File Provider](https://developer.apple.com/documentation/fileprovider) extension, the same mechanism that iCloud Drive and Dropbox use. macOS starts it when a folder is needed and stops it afterwards, so nothing has to run all the time.

- **Files are fetched** when a program opens them.
- **Space comes back by itself.** macOS removes local copies that are saved and have not been used for a while. **Remove Download** in the menu of a file does it at once.
- **Keep Downloaded** in the same menu keeps a file or folder on the Mac.

## The first time

macOS shows the files of a location only after you have allowed it. Until then the folder exists, but nothing in it can be opened. Mountli cannot do this for you.

## What to know

- Spotlight finds files by name. Their content is searchable only when they are on the Mac.
- A program that reads every file of a folder, such as a backup, fetches every file. Exclude the location there.

## Why not a real disk?

Apple’s newer [FSKit](https://developer.apple.com/documentation/fskit) could show a location as a disk. It has no counterpart on the iPhone, and developers still report gaps with network storage. It stays an option for later. [The decision in detail](/project/decisions#file-provider-on-the-mac-instead-of-fskit)
