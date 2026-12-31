# Try it today

<Status is="works">

You can look at the interface with made-up locations. Real storage cannot be added yet, and there is no download, so you build Mountli yourself.

</Status>

## What you need

- [Git](https://git-scm.com)
- [Rust](https://rustup.rs). The right version installs itself on the first build.
- [Node.js](https://nodejs.org) 24 or newer

## In a browser

This works on every computer and needs nothing else:

```bash
git clone https://github.com/eliasthecactus/mountli
cd mountli
npm ci
npm run build
cargo run -p mountli -- serve --examples
```

Mountli prints an address. Open it on the same computer:

```
Open this address in a browser on this computer:

  http://127.0.0.1:8717/#3f1c…

Ctrl+C stops it.
```

The part after the `#` is a secret. It works until you stop Mountli, and the next start makes a new one. Whoever has the address and uses this computer can open the page, so do not pass it on.

## As an app

The app needs a few more packages of your system, see [Start here](/develop/start#the-app). Then:

```bash
npm run tauri dev
```

Choose **Show examples** on the first page.

![Mountli with four made-up locations](/screens/computer-light.webp){.only-light}
![Mountli with four made-up locations](/screens/computer-dark.webp){.only-dark}

## On the command line

```bash
cargo run -p mountli -- status --examples
```

```
Nextcloud       2 files on the way to the server
NAS at home     1 file changed in two places
Backups         everything is on the server
Old web server  not reachable, 1 file waiting
```

## Tell what you think

This is the best moment to change something. [Open an issue](https://github.com/eliasthecactus/mountli/issues) if a word is unclear or a step is missing.
