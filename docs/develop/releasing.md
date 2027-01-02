# Releasing

<Status is="planned" in="0.1">

There has been no release of the new Mountli yet.

</Status>

## How a release is made

1. Write what is new for people under **Unreleased** in `CHANGELOG.md`.
2. Set the version in `Cargo.toml`. It is the only place that has one.
3. Merge, then push a signed tag such as `v0.1.0`.

GitHub does the rest. [`packages.yml`](https://github.com/eliasthecactus/mountli/blob/main/.github/workflows/packages.yml) looks whether the commit has passed all tests, builds everything without a cache, and installs it on systems that have never seen Mountli: Windows, Ubuntu, Debian and Fedora. Only if the app starts on all of them, there is a draft with checksums, a list of all parts (SBOM) and a [proof of origin](https://docs.github.com/actions/security-guides/using-artifact-attestations-to-establish-provenance-for-builds). Nobody sees the draft before a person publishes it.

| | In the draft |
|---|---|
| Windows | An installer that needs no administrator, and `mountli.exe` alone |
| Linux, `x86_64` and `aarch64` | `.deb`, `.rpm` and `.AppImage`, and the program for the command line alone |
| Mac, iPhone, Android | Not yet, because they need [keys](#keys) |

To try the same without a release, start **Packages** under **Actions** on GitHub. The packages are at the end of the page of that run. On your own Windows or Linux, `scripts/packages.sh` builds them.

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
