# Systems compared

<Status is="planned">

Mounting is proven on all five systems first, then built. [How far that is](/develop/systems#results). The app itself already opens on Mac, Windows, Linux and iPhone, and can be built for Android.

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
- What you mark with **Keep on this device** is never removed to save space.
- A change that the server has not confirmed is never removed either, no matter how full the device is.
- Names with accents, emoji or other scripts arrive unchanged.

## Where systems differ

- **Changes made elsewhere** appear within minutes on a computer. A phone looks when you open the folder, and in the background only when the system allows it.
- **Upper and lower case:** Mac and Windows treat `Photo.jpg` and `photo.jpg` as the same file, most servers do not. If a folder contains both, Mountli shows the second one with a number.
- **Forbidden characters:** Windows does not allow names such as `a:b.txt`. Mountli shows a replacement character there and keeps the real name on the server.
