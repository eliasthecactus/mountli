# Decisions

What was decided, why, and what it costs. A decision can be reopened when its reason is no longer true.

## Start again from scratch

*31 December 2026*

The first Mountli was an app for Apple devices in Swift, with rclone inside. It is replaced completely, and none of its code is used. Its history stays in the repository.

**Why:** it could never run on Windows, Linux or Android, and reading its code showed two ways in which a save could be lost. Both came from its structure. They are now [rules with tests](/develop/saving#rules).

## Own providers instead of rclone

*31 December 2026*

**Why:** on an iPhone, the part that serves files has about 20 MB of memory. rclone needs that much just to start (20.3 to 20.8 MB, version 1.76.1, measured on a Mac with `rclone version`), and its program is 88 MB big. It also has no common way to say “replace this only if nobody changed it”.

**Cost:** over 70 services become thirteen kinds of storage. Many services speak one of them, so the form knows more than 30 by name.

## Rust for the engine

*31 December 2026*

**Why:** it runs on all systems, needs little memory, and has no pauses for cleaning up. The compiler finds many mistakes that would cost data elsewhere. [Postern](https://github.com/eliasthecactus/postern) uses it too.

**Considered:** Go, as in SSTP Connect. It is quicker to write, but its runtime alone takes a large share of the 20 MB.

## One interface for all systems

*31 December 2026*

React in Tauri, also on phones. The same interface serves the web client.

**Why:** four native interfaces would have to be built and kept equal. Mountli is mostly a folder, and its window is small.

**Cost:** it does not feel completely native everywhere. Tauri on phones is younger than on computers. The files themselves do not depend on it.

## File Provider on the Mac instead of FSKit

*31 December 2026*

**Why:** the same code works on the iPhone, and macOS takes care of local copies and the signs in Finder.

**Considered:** [FSKit](https://developer.apple.com/documentation/fskit), which could show a real disk. It does not exist on the iPhone, and [developers report](https://developer.apple.com/forums/thread/842736) missing file locks and stuck mounts on macOS 27. macFUSE needs a driver that every user would have to allow.

## Computers, phones, web client, cloud accounts

*31 December 2026*

In this order. The web client comes third because it uses what the first two need anyway: the engine, the interface and a program without a window. Mounting on phones is still proven before the first release, so that the engine cannot become too big for them.

## The web client is part of the same program

*31 December 2026*

`mountli serve`, instead of a separate server with its own code.

**Why:** one engine, one set of rules for a save, one thing to update. The tests of the interface use it from the first day, so it cannot fall behind.

**Cost:** it has to be safe from the first line, even while it only talks to the same computer. [Its rules](/web-client/security)

## Completely open source

*31 December 2026*

Everything is public under the MIT licence: code, build scripts, tests, documentation and the icon. Parts without an open licence are refused by an automatic check. [What that means](./open-source)

## On the Mac, the app works with the files. On the iPhone, the extension does

*1 January 2027*

macOS and iOS use the same kind of extension, and still need two answers to the question who has the database.

**Why:** only one process may write it. On a Mac, the app is always there, in the menu bar. The extension asks it over a socket, and macOS can end the extension at any time without any harm. On an iPhone, the app is asleep nearly always. The extension is what iOS starts, so it has to work alone. iOS also ends a process that falls asleep while it holds a lock in a shared folder. That is why the database is in the folder of the extension, where nobody else gets to.

**Cost:** the iPhone app has to ask its extension how things are going, and there is no common list of files for both. **Keep on this device** is missing on the iPhone, because Apple offers it to nobody there.

## Windows fetches whole files

*1 January 2027*

**Why:** Windows can also hand over a file piece by piece. But then `copy`, `robocopy`, PowerShell and most programs fail when they copy such a file. [What was tried](/develop/systems#windows-cloud-files)

**Cost:** a film opens on Windows when all of it is there.

## SFTP and FTP without OpenDAL

*1 January 2027*

**Why:** how a file is replaced is the heart of Mountli. For these two, the library offers no safe way to put a new version in the place of an old one, and its SFTP does not run on Windows. So Mountli uses `russh` and `suppaftp` directly.

**Cost:** more code of our own. It is tested with OpenSSH, vsftpd and ProFTPD on every change.

## Network shares with a library of our choice

*1 January 2027*

Mountli speaks SMB with the library [`smb2`](https://github.com/vdavid/smb2).

**Why:** it is written in Rust without unsafe code and without a library of the system, so it runs on all five systems and in the small memory of an iPhone extension. It sends many questions at once, checks the signature of each answer, and can replace a file in one step. A network share that the system itself mounts would be easier, but phones do not have that, and it would know nothing of an outbox or local copies.

**Cost:** the library is young and changes often. What Mountli needs from it is tested against Samba and against Windows on every change.

## The name of the program is `mountli`, its identifier `ch.benavo.mountli`

*31 December 2026*

The name and the identifier are kept from the first Mountli. The icon is new: a big and a little mountain. The identifier is registered with Apple and must never change, because every system uses it to recognise the app and its data.
