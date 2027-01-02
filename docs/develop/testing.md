# Tests

A test describes what somebody can count on, not how the code does it. When you fix a mistake, write the test first and watch it fail.

## What there is

| | Covers | Command |
|---|---|---|
| Files | Local copies, outbox, conflicts, and two devices that change everything at random | `cargo test -p mountli-files` |
| Storage | Every provider against the small WebDAV server, and [against real servers](./providers#the-tests) | `cargo test -p mountli-storage` |
| Encrypted folders | Mountli and the original programs work on the same folders in turns: the library of Cryptomator, and rclone. The first one needs Java. The second one fetches a fixed version of rclone, or takes the one that `MOUNTLI_RCLONE` names | `crates/storage/tests/vault/run.sh` and `crates/storage/tests/crypt/run.sh` |
| Engine | Locations, logins, settings, calls | `cargo test -p mountli-engine` |
| Web server | Who gets in and who does not, guessing passwords, HTTPS, files in parts, uploads that break off | `cargo test -p mountli-web` |
| Container | The image as people use it: no start without a password, and a visitor through a proxy | `scripts/container.sh` |
| Command line | The real program, with its real output | `cargo test -p mountli` |
| Real folders | [The conditions for a mount](./systems#proving-a-mount) and how programs save, with a real folder on Linux and Windows | `cargo test -p mountli --test mount` |
| Explorer | What programs, others and a crash do to a folder on Windows, with the real program and without the app or the server in between. One test lets both sides change the same few files at random, with crashes, and then looks whether anything is lost. It prints its seed, and `SEED` repeats the same steps | `cargo test -p mountli --test explorer`, on Windows |
| Android | The same conditions in an emulator, with Android 8 and 15 | on GitHub, or [by hand](./systems#try-it-yourself) |
| iPhone | A program that works with the folder like a person, in simulators with iOS 18 and iOS 26 | `scripts/apple.sh check` |
| Finder | The same in the real Finder. It has to be allowed by hand first, so it cannot run on GitHub | `scripts/apple.sh test` |
| Interface, small | Sizes, times, sentences, addresses, forms | `npm test` |
| Interface, real | The built interface with the real engine in a browser, as a computer and as a phone, light and dark, with a check for accessibility | `npm run test:e2e` |
| App | The real app starts and shows its first page, on Mac, Windows, Linux and Android | `npm run test:smoke` |
| Documentation | It builds, and no link leads nowhere | `npm run docs:build` |

The tests in a browser start a server of their own each, on a free port, with a folder that disappears afterwards. They can run side by side and never touch your data.

## Rules

- **Skipped means failed.** If something cannot be tested on a system, the test is not listed there. It never reports success without having run. The first Mountli had a test that was green 75 times and had not run once.
- **No waiting by the clock.** A test waits for something to happen, not for two seconds.
- **No second attempt.** A test that sometimes fails has found something, or is wrong. Both need a person.
- **Real over imitated.** A server from a container is better than a replica of one. Imitations are for what a real server does not do on request, such as answering with half a file.
