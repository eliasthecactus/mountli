# How a save works

<Status is="works">

These rules are built, and each of them has tests that run with every change.

</Status>

This is the most important page of the project. Everything else can be repaired with an update. A lost file cannot.

**The promise:** at every moment, also after a crash or a power cut, the server holds either the complete old file or the complete new one. And as long as it holds the old one, your new one is safe on your device.

## The six steps

<SaveSteps />

## The outbox is a difference, not a list

Mountli stores two places for every file and folder: where it is **here**, and where it is **on the server**. It also stores two numbers: the version that was written here last, and the version that the server has confirmed. Whatever differs still has to be done.

There is no list of tasks that could get out of step with the files. After a crash, the next round compares again and continues. Every step can be repeated without harm, because nobody can know whether the last one was still completed before the power went out.

In each round, the engine takes the next step that is possible:

1. New folders
2. New names and new places. If two files swap their names, one of them gets a hidden name for a moment.
3. Deletions
4. Uploads run next to this, up to four at a time.

If a server cannot be reached, the attempts get rarer, from five seconds to five minutes.

## Rules

### Every version has a number that only goes up

Each change on this device gets the next number, and a number is never used twice. What the server calls a version, such as an ETag, is stored next to it and never mixed with it.

*Why:* in the first Mountli, a file that was set back to an earlier version looked as if it had already been uploaded. The next edit was skipped in silence.

### “Replace” is defined by each provider

There is no common “rename over the old one”. Each provider says [how a file is replaced](./providers#how-a-file-is-replaced) on its storage, and has to prove it with the same tests as all others.

*Why:* on Google Drive, moving a file onto another leaves two files with the same name. OneDrive and Dropbox may refuse.

### A listing never reads files

Names, sizes, times and the mark of the server are enough.

*Why:* an SFTP server has to read a whole file to calculate its checksum. Opening a folder with films then takes minutes.

### A conflict is decided by the version on the server, not by the clock

The engine remembers which version you opened. If the server has another one now, [both stay](/guide/conflicts). Clocks of computers are wrong too often to decide this.

### A lost answer is not a failure

A connection can break after the server has done everything and before its answer arrives. So before an upload counts as a conflict, the engine compares the content. If the server has exactly what was sent, the save is done.

### Deletion needs doubt

- More than 50 files at once wait until you agree.
- A folder that had files a minute ago and is empty now gets a second look.
- An error is never understood as “there is nothing”.
- A folder gets a hidden name before it is deleted, so that nobody can put anything into it in the last moment. If somebody has changed something in it, it comes back.
- If a file was deleted in one place and changed in the other, the change stays.

### Space is freed only behind the outbox

A local copy may go when the server has confirmed exactly this version, no program has the file open, and it is not marked **Keep on this device**. There is no exception for a full disk.

## How this is tested

- **Two devices:** both make random changes at the same time. Answers get lost, files arrive only half, the server refuses, and one of the devices is ended and started again. In the end, both devices and the server must show the same, and every text that somebody saved and nobody replaced or deleted must still be there. 32 such stories run with every change, and more than a thousand have run in total. The mistakes they found became tests of their own.
- **Pull the plug:** the engine is ended in the middle of its steps, and started again with the same data.
- **A difficult server:** one that answers late, not at all, or with half a file.

Try one story yourself:

```bash
SEED=42 cargo test -p mountli-files --test chaos -- --nocapture
```
