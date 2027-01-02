# Open source

Mountli is free, and all of it is open: the engine, the apps, the web client, the tests, the build scripts, this documentation and the icon. Everything is in [one public repository](https://github.com/eliasthecactus/mountli) under the [MIT licence](https://github.com/eliasthecactus/mountli/blob/main/LICENSE).

## What you may do

Use it, also at work. Change it. Pass it on, also as part of something you sell. The only condition: keep the licence and the copyright note.

There is no warranty. This is part of the licence, and it is also true: keep a backup.

## What we hold ourselves to

- **Only open parts.** For every change, a check looks at the licence of each library and refuses those that are not open.
- **Nothing hidden.** No Firebase, no Google Play Services, no statistics, no advertising, and no paid version with more in it.
- **You can build it yourself.** [One command per system.](/develop/start) What you cannot get are the keys that sign the official releases.
- **Builds in public.** Releases are built by GitHub from the public source. [You can check that.](/develop/releasing#check-a-download)
- **Decisions in public.** [Why things are as they are](./decisions) is written down, with the disadvantages.

## Other people’s work

Mountli stands on the shoulders of many projects, first of all [Tauri](https://tauri.app), [Apache OpenDAL](https://opendal.apache.org), [SQLite](https://sqlite.org), [Tokio](https://tokio.rs), [React](https://react.dev) and [Lucide](https://lucide.dev). `Cargo.lock` and `package-lock.json` name every one of them. From release 0.1 on, the app shows their licences.

The fonts and the names of services belong to their owners. Mountli is not connected to any of the storage services it works with.

## Help

- **Try it and say what is unclear.** This is the most useful thing at the moment.
- **Improve a page.** Each one has a link at the bottom that leads to its text.
- **Write code.** [Start here](/develop/start), and please open an issue before a bigger change.
- **Translate.** Mountli speaks English, German, French and Italian. Say where a sentence sounds wrong, or [add a language](/develop/interface#languages).
