# Calls of the engine

<Status is="works">

These are all the calls there are today.

</Status>

The interface, the web client and the command line use the engine through one function: the name of a call and its parameters as JSON. In Rust, this is `Engine::call`. In the interface, it is `call` in `src/lib/engine.ts`.

| Call | Parameters | Does |
|---|---|---|
| `overview` | none | Everything the first page needs |
| `settings.set` | `{ "settings": Settings }` | Stores the settings |
| `examples.show` | `{ "on": true }` | Shows made-up locations until Mountli ends |
| `ready` | none | The interface says that it is on the screen. For tests. |

Every call that changes something answers with the new overview, so the interface never has to guess what is true now. `ready` answers with `null`.

## Overview

```json
{
  "version": "0.1.0",
  "examples": true,
  "settings": { "theme": "system" },
  "locations": []
}
```

`theme` is `system`, `light` or `dark`.

## Location

```json
{
  "id": "cloud",
  "name": "Nextcloud",
  "provider": "webdav",
  "address": "cloud.example.ch",
  "readOnly": false,
  "place": "sending",
  "waiting": { "files": 2, "bytes": 214000000 },
  "conflicts": 0,
  "unreachableSince": null,
  "space": { "used": 3200000000, "limit": 20000000000 },
  "activity": [
    { "name": "Offer.docx", "kind": "file", "place": "sending", "event": "sending", "percent": 64 }
  ],
  "kept": ["Meeting notes"]
}
```

- `provider` is `webdav`, `sftp` or `s3`.
- `place` is where the files are: `both`, `sending`, `server`, `conflict` or `unreachable`. The interface draws it as [two dots](/guide/two-dots).
- `kind` is `file`, `folder` or `image`.
- Sizes are in bytes, times in seconds since 1970.

| `event` | Also has |
|---|---|
| `sending` | `percent` |
| `queued`, `listed` | `bytes` |
| `saved` | `at`, `files` |
| `opened` | `at` |
| `changed`, `held` | nothing |

The engine sends facts, never sentences. The words are in the interface, in one file, so that a second language can be added.

## Problems

```json
{ "code": "in-use", "message": "Mountli is already running with this data. Close it there first." }
```

`message` is for people and may change. `code` stays the same:

| `code` | |
|---|---|
| `in-use` | Another process has the data |
| `too-new` | A newer Mountli wrote the data |
| `unknown-call` | There is no such call |
| `invalid` | The parameters are wrong |
| `folder` | The data folder cannot be used |
| `database` | SQLite reported a problem |

## Over HTTP

`mountli serve` offers the same calls to the web client:

| | |
|---|---|
| `POST /api/session` | Trades the secret from the address, `{ "secret": "…" }`, for a cookie |
| `POST /api/call/<name>` | A call, with the parameters as the body |

A call without a session gets `401`, one from another page or to another name `403`, wrong parameters `400`, and an unknown name `404`. This is not a public interface: it can change with every version.
