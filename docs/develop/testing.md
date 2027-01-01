# Tests

A test describes what somebody can count on, not how the code does it. When you fix a mistake, write the test first and watch it fail.

## What there is today

| | Covers | Command |
|---|---|---|
| Engine | Database, lock, settings, calls | `cargo test -p mountli-engine` |
| Web server | Who gets in, and who does not | `cargo test -p mountli-web` |
| Command line | The real program, with its real output | `cargo test -p mountli` |
| Storage | Listing, reading and a server that disappears, over WebDAV | `cargo test -p mountli-storage` |
| Real folders | [The conditions for a mount](./systems#proving-a-mount), with a real folder on Linux and Windows | `cargo test -p mountli --test mount` |
| Android folder | The same conditions, in an emulator | on GitHub, or [by hand](./systems#try-it-yourself) |
| iPhone folder | The extension builds. The conditions are checked by hand | `scripts/apple.sh phone` |
| Interface, small | Sizes, times, sentences, addresses | `npm test` |
| Interface, real | The built interface with the real engine in a browser, as a computer and as a phone, light and dark, with a check for accessibility | `npm run test:e2e` |
| App | The real app starts and shows its first page, on Mac, Windows and Linux | `npm run test:smoke` |
| Phones | The app builds for iPhone and Android | on GitHub |
| Documentation | It builds, and no link leads nowhere | `npm run docs:build` |

The tests in a browser start a server of their own each, on a free port, with a folder that disappears afterwards. They can run side by side and never touch your data.

## What comes with the first storage

| | Covers |
|---|---|
| The same tests for every provider | [What they contain](./providers#the-tests), against Nextcloud, OpenSSH and MinIO in containers |
| Pull the plug | The engine is stopped after each step of a save, and started again |
| Two devices | Thousands of random changes and interruptions. No content may be missing in the end |
| Finder and iPhone | The conditions for a mount in Finder, and the memory on a real iPhone |

## Rules

- **Skipped means failed.** If something cannot be tested on a system, the test is not listed there. It never reports success without having run. The first Mountli had a test that was green 75 times and had not run once.
- **No waiting by the clock.** A test waits for something to happen, not for two seconds.
- **No second attempt.** A test that sometimes fails has found something, or is wrong. Both need a person.
- **Real over imitated.** A server from a container is better than a replica of one. Imitations are for what a real server does not do on request, such as answering with half a file.
