# How a save works

<Status is="planned" in="0.1">

These are the rules the engine is built by. Each one gets a test before the code that needs it.

</Status>

This is the most important page of the project. Everything else can be repaired with an update. A lost file cannot.

**The promise:** at every moment, also after a crash or a power cut, the server holds either the complete old file or the complete new one. And as long as it holds the old one, your new one is safe on your device.

## The six steps

<SaveSteps />

The outbox entry records which step was finished. After a restart, the engine continues there. Every step can be repeated without harm, because nobody can know whether the last one was still completed before the power went out.

## Rules

### Every version has a number that only goes up

Each change on this device gets the next number, and a number is never used twice. What the server calls a version, such as an ETag, is stored next to it and never mixed with it.

*Why:* in the first Mountli, a file that was set back to an earlier version looked as if it had already been uploaded. The next edit was skipped in silence.

### “Replace” is defined by each provider

There is no common “rename over the old one”. Each provider says how a file is replaced on its storage, and has to prove it with the same tests as all others.

*Why:* on Google Drive, moving a file onto another leaves two files with the same name. OneDrive and Dropbox may refuse.

### A listing never reads files

Names, sizes, times and the mark of the server are enough. Checksums are only used for the one file that is being transferred.

*Why:* an SFTP server has to read a whole file to calculate its checksum. Opening a folder with films then takes minutes.

### A conflict is decided by the server’s version, not by the clock

The engine remembers which version you opened. If the server has another one now, it is a conflict. Clocks of computers are wrong too often to decide this.

### Deletion needs doubt

- More than 50 files at once wait until you agree.
- A folder that had files a minute ago and is empty now counts as a fault, unless a second look confirms it.
- An error is never understood as “there is nothing”.

### Space is freed only behind the outbox

A local copy may go when the server has confirmed exactly this version, no program has the file open, and it is not marked **Keep on this device**. There is no exception for a full disk.

## The states of an entry

| State | Means | Leads to |
|---|---|---|
| `noted` | The change is on the disk of this device | `checked`, `conflict` |
| `checked` | The server still has the version that was opened | `sent` |
| `sent` | The new version is complete on the server, under a temporary name or as part of one request | `swapped`, `checked` |
| `swapped` | The server says that the new version is in place | `done`, `conflict` |
| `conflict` | Both versions are being kept. Becomes a new file with an entry of its own | `noted` |
| `done` | A second question has confirmed it. The entry is removed | |

If a server cannot be reached, the entry stays where it is. Attempts get rarer, up to one every five minutes, and start again at once when the network changes.

## How this is tested

- **Pull the plug:** the engine is stopped after each step and before each write, then started again. The check at the end: old or new, never something in between, and nothing forgotten.
- **Two devices:** thousands of random changes on both sides, with random interruptions. In the end, both show the same, and every content that was ever saved still exists somewhere.
- **A difficult server:** one that answers late, twice, not at all, or with half a file.
