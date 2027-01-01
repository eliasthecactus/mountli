# Systems compared

<Status is="partly">

Folders you can write to are built for all five systems. Nobody has used them every day yet, and there is no download. [What was tried, and how](/develop/systems#results)

</Status>

Each system has an official way for programs to bring files into it. Mountli uses that one and installs no driver.

| System | Mountli builds on | Your files appear in | Local copies are managed by |
|---|---|---|---|
| [Mac](./mac) | File Provider, like iCloud Drive | Finder, under Locations | macOS |
| [iPhone, iPad](./iphone) | File Provider | Files, and the file picker of every app | iOS |
| [Windows](./windows) | Cloud Files, like OneDrive | Explorer, in the sidebar | Windows |
| [Linux](./linux) | FUSE 3 | `~/Mountli`, in every program | Mountli, within a limit you set |
| [Android](./android) | Documents provider | System file picker and Files | Mountli, within a limit you set |
| [Browser](/web-client/) | Mountli’s own file view | A page on your own address | Nothing is stored in the browser |

## What you can count on everywhere

- A file you have opened can be opened again without a network.
- What you mark with **Keep on this device** is never removed to save space. Only the iPhone has no such choice.
- A change that the server has not confirmed is never removed either, no matter how full the device is.
- Names with accents, emoji or other scripts arrive unchanged.

## Where systems differ

- **Changes made elsewhere** appear when you open a folder. On a computer, they also appear by themselves: [within seconds](/guide/changes), if the server can tell, and otherwise because Mountli looks every 20 seconds at the folders you used last. A phone looks when you open the folder.
- **Upper and lower case:** Mac and Windows treat `Photo.jpg` and `photo.jpg` as the same file, most servers do not. If a folder on the server contains both, only one of them appears on Windows. Both stay on the server.
- **Forbidden characters:** Windows does not allow names such as `a:b.txt`. Such files are left out there.
- **Files that programs write for themselves**, such as `.DS_Store`, `Thumbs.db` or `~$Letter.docx`, stay on your device and never reach the server.
