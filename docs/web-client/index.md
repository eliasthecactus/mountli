# Files in a browser

<Status is="partly">

`mountli serve` opens the interface in a browser on the same computer. Browsing files comes with release 0.3.

</Status>

A browser cannot show a folder in Finder or Explorer. So the web client brings its own view of your files: open, preview, download, upload, rename, move and delete. Nothing has to be installed on the device you use.

## When it helps

- On a computer where you may not install anything
- On a device that Mountli has no app for, such as a Chromebook
- For somebody in your family who only wants to look at the photos

If you use your files every day on the same device, the app is better. Only there do your programs open them directly.

## It is the same Mountli

The web client is not a second product. It is the same engine, the same interface and the same program, `mountli`, which answers a browser instead of a window. A save goes through the [same steps](/develop/saving), and conflicts are kept in the same way.

The two dots mean the same as well, with one difference: the left dot is the machine that Mountli runs on, not the device you hold in your hand.

## Today

```bash
mountli serve
```

It listens only on the computer it runs on. The address contains a secret that is new at every start.

[How to look at it with made-up locations](/guide/try-it)

## In release 0.3

- [Run it on a NAS or home server](./server), as a container or as one program
- A password, sessions you can end, and HTTPS
- [Rules that keep it safe](./security)
