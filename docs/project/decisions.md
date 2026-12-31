# Decisions

What was decided, why, and what it costs. A decision can be reopened when its reason is no longer true.

## Start again from scratch

*31 December 2026*

The first Mountli was an app for Apple devices in Swift, with rclone inside. It is replaced completely, and none of its code is used. Its history stays in the repository.

**Why:** it could never run on Windows, Linux or Android, and reading its code showed two ways in which a save could be lost. Both came from its structure. They are now [rules with tests](/develop/saving#rules).

## Own providers instead of rclone

*31 December 2026*

**Why:** on an iPhone, the part that serves files has about 20 MB of memory. rclone needs that much just to start (20.3 to 20.8 MB, version 1.76.1, measured on a Mac with `rclone version`), and its program is 88 MB big. It also has no common way to say “replace this only if nobody changed it”.

**Cost:** over 70 services become three at the start and seven later. An `rclone.conf` can be imported, and encrypted folders stay compatible.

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

In this order. The web client comes third because it uses what the first two need anyway: the engine, the interface and the agent. Mounting on phones is still proven before the first release, so that the engine cannot become too big for them.

## The web client is part of the same program

*31 December 2026*

`mountli serve`, instead of a separate server with its own code.

**Why:** one engine, one set of rules for a save, one thing to update. The tests of the interface use it from the first day, so it cannot fall behind.

**Cost:** it has to be safe from the first line, even while it only talks to the same computer. [Its rules](/web-client/security)

## Completely open source

*31 December 2026*

Everything is public under the MIT licence: code, build scripts, tests, documentation and the icon. Parts without an open licence are refused by an automatic check. [What that means](./open-source)

## The name of the program is `mountli`, its identifier `ch.benavo.mountli`

*31 December 2026*

The name and the identifier are kept from the first Mountli. The icon is new: a big and a little mountain. The identifier is registered with Apple and must never change, because every system uses it to recognise the app and its data.
