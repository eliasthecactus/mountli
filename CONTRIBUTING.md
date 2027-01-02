# Contributing

Reports, ideas and pull requests are welcome. For something larger, please open an issue first, so that we agree on the direction before you spend your evening on it.

## Setting up

You need [Node.js 24](https://nodejs.org) and [Rust](https://rustup.rs). The right version of Rust installs itself.

```bash
npm ci
npm run build
npm run web -- --examples
```

This opens the interface in a browser, with the real engine and made-up locations. For the app and for phones, see [Start here](https://eliasthecactus.github.io/mountli/develop/start).

## The parts

| Folder | What it is |
|---|---|
| `crates/engine` | Everything that could lose data. It knows nothing about windows or systems. |
| `crates/web` | Serves the interface to a browser, and decides who gets in |
| `crates/cli` | The program `mountli` |
| `src-tauri` | The app around the engine |
| `src` | The interface, in React and TypeScript |
| `docs` | The documentation site |

## Checks

```bash
npm run check          # formatting, lint, types
npm test               # logic of the interface
npm run build          # the interface becomes part of the programs, so it comes first
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The interface in a real browser, once with `npx playwright install chromium`:

```bash
cargo build -p mountli
npm run test:e2e
```

GitHub runs all of this on Mac, Windows and Linux, and builds the apps for iPhone and Android.

## House rules

- **A saved file comes before everything else.** A change to [how a save works](https://eliasthecactus.github.io/mountli/develop/saving) starts with a test that fails.
- An adapter for a system decides nothing. Decisions belong into the engine.
- Logins never reach the interface, and neither logins nor file names reach a log.
- A test that is skipped counts as failed.
- Every word that people read is in `src/lib/words/`, `src/lib/providers.ts` or `words/`, in every language. It says what happened and what to do next.
- Libraries need an open licence. `deny.toml` and `scripts/licences.mjs` have the list.
- The documentation says what works today. It changes in the same pull request as the program.

By contributing, you agree that your work is published under the [MIT licence](LICENSE). Please be kind to each other, see the [code of conduct](CODE_OF_CONDUCT.md).
