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
| `location.test` | `{ "form": Form, "id": "…" }` | Asks the server whether it works, and changes nothing. `id` only for a location that exists. |
| `vault.create` | `{ "form": Form, "id": "…" }` | Makes an [encrypted folder](#encrypted-folders) out of an empty one. `id` as above. |
| `location.add` | `{ "form": Form }` | Adds a location |
| `location.change` | `{ "id": "…", "form": Form }` | Changes a location |
| `location.remove` | `{ "id": "…", "force": false }` | Removes a location. With changes that wait, only with `force`. |
| `location.pause` | `{ "id": "…", "paused": true }` | Disconnects or connects |
| `location.retry` | `{ "id": "…" }` | Tries again now |
| `location.deletions` | `{ "id": "…", "agree": true }` | Decides about many deletions at once |
| `conflict.decide` | `{ "id": "…", "file": 7, "choice": "both" }` | `both`, `mine` or `other` |
| `files.list` | `{ "id": "…", "folder": 7 }` | What is in a folder. Without `folder`, the first one. |
| `files.keep` | `{ "id": "…", "file": 7, "keep": true }` | Keeps a file on this device |
| `files.free` | `{ "id": "…", "file": 7 }` | Frees the space of a file |
| `login.begin` | `{ "form": Form, "id": "…" }` | Starts a [login in the browser](#signing-in-with-the-browser) |
| `login.state` | `{ "login": "…" }` | Says how far it is |
| `login.cancel` | `{ "login": "…" }` | Ends it |

Every call that changes something answers with the new overview, so the interface never has to guess what is true now. `ready`, `location.test`, `vault.create` and `login.cancel` answer with `null`, `files.list` with the folder.

## Overview

```json
{
  "version": "0.1.0",
  "examples": true,
  "settings": { "theme": "system" },
  "signIn": { "here": true, "known": ["dropbox"] },
  "locations": []
}
```

- `theme` is `system`, `light` or `dark`.
- `signIn.here` says whether the browser can lead back to Mountli. Only then do Dropbox, Google Drive and OneDrive work.
- `signIn.known` lists the services with which this build is registered. All others need a client ID from the person.

## Form

```json
{
  "name": "Nextcloud",
  "provider": "webdav",
  "options": { "address": "https://cloud.example.ch", "preset": "nextcloud" },
  "secrets": { "password": "…" },
  "login": "3f0c…",
  "readOnly": false,
  "limit": 20000000000
}
```

Secrets only go in this direction. For a location that exists, an empty secret means that the old one stays. `login` is the number of a finished login in the browser. What came out of it goes before everything in the form.

| `provider` | `options` | `secrets` |
|---|---|---|
| `dropbox`, `googledrive`, `onedrive` | `client`, `folder` | `client`, only for Google. The lasting key comes from the login. |

## Encrypted folders

Every form can have the secret `vault`, the password of a folder that is encrypted with Cryptomator. The location then has the option `vault` with the value `cryptomator`, which says that it is one and nothing else. It stays when the password gets lost.

| `code` | Means |
|---|---|
| `vault-password` | The password is wrong or missing. The login of the server was fine, otherwise it is `login`. |
| `vault-empty` | The folder is empty. Ask the person, and then call `vault.create` with the same form. |
| `vault-missing` | There is something else in this folder, and no vault |
| `vault-unusable` | It is a vault that Mountli cannot open or may not create. The message says why. |
| `damaged` | The content of a file or folder is not what somebody with the password has written |

## Signing in with the browser

1. `login.begin` answers with `{ "login": "3f0c…", "address": "https://…" }`. The engine opens no browser. The web client opens the address itself. In the app, the window only has the number: the call `login.open` of the app asks the engine for the address and opens it.
2. `login.state` answers with `{ "state": "waiting" }` until something happens. Ask about once in a second.
3. In the end, it is `{ "state": "done", "user": "anna" }` or `{ "state": "failed", "problem": Problem }`. `user` is `null` if the service does not say it.
4. Pass the number on as `login` in the form, to `location.test`, `location.add` or `location.change`. The location has the login from then on, and the number is used up.

What came out of the login never leaves the engine. A login ends after 10 minutes without an answer, and a finished one that nobody uses after 30 minutes. Cancel a login when the person leaves the form. The engine then also gives an unused app password back to the Nextcloud.

`login.begin` works for `webdav`, if the server is a Nextcloud, and for `dropbox`, `googledrive` and `onedrive`.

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

- `provider` is `webdav`, `sftp`, `ftp`, `s3`, `azure`, `gcs`, `swift`, `seafile`, `koofr`, `pcloud`, `dropbox`, `googledrive` or `onedrive`.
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
| `login` | The server does not accept the login |
| `address` | The address or another entry of the form is wrong |
| `login-declined` | The person said no in the browser |
| `login-late` | Nobody confirmed the login in time |
| `login-over` | There is no finished login with this number |
| `login-again` | The address is another one now, so the stored login is not used for it |
| `login-elsewhere` | This login needs a browser on the same computer |
| `login-port` | Another program uses the port that the login needs |
| `examples` | Not possible while made-up locations are shown |

## Over HTTP

`mountli serve` offers the same calls to the web client:

| | |
|---|---|
| `POST /api/session` | Trades the secret from the address, `{ "secret": "…" }`, for a cookie |
| `POST /api/call/<name>` | A call, with the parameters as the body |

A call without a session gets `401`, one from another page or to another name `403`, wrong parameters `400`, and an unknown name `404`. This is not a public interface: it can change with every version.
