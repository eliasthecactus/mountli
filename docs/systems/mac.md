# Mac

<Status is="partly">

Works, tested in Finder on macOS 27: open, save, move, delete, keep, and changes without a network. Nobody has used it every day yet, and you have to [build it yourself](/develop/start#on-a-mac).

</Status>

Your locations appear in the sidebar of Finder under **Locations**, next to your disks. In Terminal they are under `~/Library/CloudStorage/`.

## How it works

Mountli brings a [File Provider](https://developer.apple.com/documentation/fileprovider) extension, the same mechanism that iCloud Drive and Dropbox use. macOS starts it when a folder is needed and stops it afterwards. Mountli itself has to run for that. It sits in the menu bar, also when its window is closed, and can start when you log in.

- **Files are fetched** when a program opens them. If it only needs a part, only that part is fetched.
- **A save** goes from Finder to Mountli, and from there to the server. Until the server has confirmed it, the file has the sign for an upload.
- **Space comes back by itself.** macOS removes local copies that are saved and have not been used for a while. **Remove Download** in the menu of a file does it at once.
- **Keep on this device** in Mountli fetches a file or a whole folder at once and keeps it on the Mac. What others add or change there later comes by itself, as soon as Mountli hears about it. Mountli has to be open for that, and fetches the rest when you open it again.

## The first time

macOS shows the files of a location only after you have allowed it. Until then the folder exists, but nothing in it can be opened. Mountli cannot do this for you:

1. Add your first location in Mountli. Before that, macOS says “0 extensions installed” and has no switch for it.
2. Open **System Settings**, then **General**, then **Login Items & Extensions**.
3. Press the **ⓘ** next to **Mountli**, and switch **File Provider** on.

If System Settings was open already, quit it first. Otherwise, it can show an old list.

A program that looks into the folder for the first time, such as Terminal, needs your permission as well. macOS asks by itself.

## What to know

- Spotlight finds files by name. Their content is searchable only when they are on the Mac.
- A program that reads every file of a folder, such as a backup, fetches every file. Exclude the location there.

## Why not a real disk?

Apple’s newer [FSKit](https://developer.apple.com/documentation/fskit) could show a location as a disk. It has no counterpart on the iPhone, and developers still report gaps with network storage. It stays an option for later. [The decision in detail](/project/decisions#file-provider-on-the-mac-instead-of-fskit)
