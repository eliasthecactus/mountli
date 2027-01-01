# Files in a browser

<Status is="partly">

The web client is built and tested. A container image to download comes with release 0.3, and until then you build it yourself.

</Status>

A browser cannot show a folder in Finder or Explorer. So the web client brings its own view of your files. Nothing has to be installed on the device you use.

## What you can do

- **Look around** in all your locations, or only in those that you choose
- **Search** for files and folders by their name. Mountli knows the folders that were opened before, and does not go through the whole server.
- **Look at** pictures, films, music and text. A film starts at once, and you can jump to the middle.
- **Download** a file. An interrupted download goes on where it stopped.
- **Upload** files, with the button or by dragging them into the window. If a name is taken, Mountli asks before it replaces anything.
- **New folder**, **Rename**, **Move** and **Delete**
- **Earlier versions** of a file, [where the storage has them](/guide/versions)
- **The trash** of the server, [where Mountli can show it](/guide/trash)
- Everything else that you know from the app: adding locations, conflicts, files that are always kept

PDF, Word and Excel files are downloaded. Mountli does not show them, [for a good reason](./security#files-are-strangers).

## When it helps

- On a computer where you may not install anything
- On a device that Mountli has no app for, such as a Chromebook
- For somebody in your family who only wants to look at the photos

If you use your files every day on the same device, the app is better. Only there do your programs open them directly.

## It is the same Mountli

The web client is not a second product. It is the same engine, the same interface and the same program, `mountli`, which answers a browser instead of a window. A save goes through the [same steps](/develop/saving), and conflicts are kept in the same way.

The two dots mean the same as well, with one difference: the left dot is the machine that Mountli runs on, not the device you hold in your hand.

## On your own computer

```bash
mountli serve
```

It accepts only the computer it runs on. The address contains a secret that is new at every start. [Look at it with made-up locations](/guide/try-it)

## For all your devices

[Run it on a NAS or home server](./server), with a password and HTTPS. Read first [how to keep it safe](./security).
