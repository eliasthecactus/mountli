# Releasing

<Status is="planned" in="0.1">

There has been no release of the new Mountli yet.

</Status>

## How a release is made

1. Write what is new for people under **Unreleased** in `CHANGELOG.md`.
2. Set the version in `Cargo.toml`. It is the only place that has one.
3. Merge, then push a signed tag such as `v0.1.0`.

GitHub does the rest: all tests, the builds for every system into a draft, checksums, a list of all parts (SBOM) and a [proof of origin](https://docs.github.com/actions/security-guides/using-artifact-attestations-to-establish-provenance-for-builds). If anything fails, nobody sees the draft.

## Check a download

Every release contains `SHA256SUMS`. On a Mac or Linux:

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

The proof says that GitHub built the file from the public source, and from which commit:

```bash
gh attestation verify Mountli_0.1.0_aarch64.dmg --repo eliasthecactus/mountli
```

## Keys

The code is open, the keys are not. They live in the GitHub environment `release`, which only version tags can use.

| | For | Without it |
|---|---|---|
| Developer ID from Apple | Mac, together with a profile for the shared folder | The extension does not start |
| App Store Connect | iPhone, TestFlight | No version for iPhone |
| Certificate for Windows | Installer | SmartScreen warns |
| Android key | `.apk` and Google Play | Android refuses updates |
| Update key | Updates inside the app | The app refuses updates |

A fork needs its own keys, and its own identifier instead of `ch.benavo.mountli`.

## Versions

Mountli follows [Semantic Versioning](https://semver.org). From 1.0 on, a new major version means that an older Mountli can no longer read the data. Before 1.0, any version may do so, and the changelog says it.
