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
| `locations.export` | `{ "password": "…" }` | Answers with the text of a file that has [all locations](#a-file-with-all-locations) in it. Without `password`, the logins are not in it. |
| `locations.import` | `{ "text": "…", "password": "…" }` | Adds every location from such a file that is not here yet |
| `location.add` | `{ "form": Form }` | Adds a location |
| `location.change` | `{ "id": "…", "form": Form }` | Changes a location. With another folder or bucket it starts from the beginning, and is refused with `waiting` as long as changes for the old one are on their way. |
| `location.remove` | `{ "id": "…", "force": false }` | Removes a location. With changes that wait, only with `force`. |
| `location.pause` | `{ "id": "…", "paused": true }` | Disconnects or connects |
| `location.retry` | `{ "id": "…" }` | Tries again now |
| `location.deletions` | `{ "id": "…", "agree": true }` | Decides about many deletions at once |
| `conflict.decide` | `{ "id": "…", "file": 7, "choice": "both" }` | `both`, `mine` or `other` |
| `files.list` | `{ "id": "…", "folder": 7 }` | What is in a folder. Without `folder`, the first one. |
| `files.find` | `{ "id": "…", "text": "letter" }` | Everything that is known and has this text in its name, at most 200, the newest first. Each with the number and the path of its folder. |
| `files.keep` | `{ "id": "…", "file": 7, "keep": true }` | Keeps a file on this device |
| `files.free` | `{ "id": "…", "file": 7 }` | Frees the space of a file |
| `files.create` | `{ "id": "…", "folder": 7, "name": "…" }` | A new folder. Without `folder`, in the first one. |
| `files.move` | `{ "id": "…", "file": 7, "folder": 9, "name": "…" }` | A new place or a new name, or both. Never replaces anything. |
| `files.remove` | `{ "id": "…", "file": 7 }` | Deletes a file, or a folder with everything in it |
| `files.versions` | `{ "id": "…", "file": 7 }` | Earlier versions that the server has, the newest first. Each with `id`, `size` and `modified`. |
| `files.restore` | `{ "id": "…", "file": 7, "version": "…" }` | Makes one of them the newest version. Answers when the server has it. |
| `files.trash` | `{ "id": "…" }` | What was deleted on the server and can come back: `{ "items": […], "more": false }`, the newest first. Each item with `id`, `name`, `kind`, the folder `place`, and `size` and `deleted`, which are `null` if the server does not say them. |
| `files.recover` | `{ "id": "…", "item": "…" }` | Puts one of them back to where it was. Never replaces anything. Answers with its path, `{ "path": "/Work/Plan.txt" }`, which has another name if the old one was taken. |
| `files.space` | `{ "id": "…" }` | How much room the server has, in bytes: `{ "free": 431000000000, "total": 1000000000000 }`, or `null` if it does not say it. An answer can be a minute old. |
| `photos.allowed` | `{ "ask": true }` | Whether the app may see the photos of this iPhone: `true` or `false`. With `ask`, iOS asks the person first, or opens its settings if the answer was no before. Everywhere else it is always `true`, and on Android the window asks the system itself. |
| `login.begin` | `{ "form": Form, "id": "…" }` | Starts a [login in the browser](#signing-in-with-the-browser) |
| `login.state` | `{ "login": "…" }` | Says how far it is |
| `login.cancel` | `{ "login": "…" }` | Ends it |

Every call that changes something answers with the new overview, so the interface never has to guess what is true now. `ready`, `location.test`, `vault.create` and `login.cancel` answer with `null`, `files.list` with the folder, `files.find` with what was found, `files.versions` with a list, `files.trash` and `files.recover` as described above, and `files.space` with the room on the server.

## Overview

```json
{
  "version": "0.1.0",
  "examples": true,
  "can": { "keep": true, "pause": true, "limit": true, "manage": true, "local": true, "saveMoney": true, "photos": false },
  "settings": { "theme": "system", "upload": 0, "download": 0, "hours": null, "quiet": false, "language": null },
  "signIn": { "here": true, "known": ["dropbox"] },
  "locations": []
}
```

- `can` is what differs from system to system: whether a person can keep files on this device, pause a location, limit the space for local copies, save mobile data, and bring the photos of a phone. `manage` is false in a browser that may not change locations and settings.
- `theme` is `system`, `light` or `dark`. `upload` and `download` are limits in bytes per second for all locations together, and zero is no limit. `hours` says when these limits count: `{ "from": 480, "to": 1080, "workdays": true }` in minutes since midnight, or `null` for always. If it ends before it begins, it ends on the next day. With `quiet`, the app on a computer shows no notices of the system. `settings.set` replaces all settings, and what is missing gets its usual value.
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
  "limit": 20000000000,
  "never": ["node_modules", "*.iso"],
  "everything": false,
  "saveMoney": true,
  "photos": "/Photos"
}
```

`never` are names that are [never uploaded](/guide/control#names-that-are-never-uploaded). With `everything`, all files are always on this device as well. With `saveMoney`, changes [wait for Wi-Fi](/guide/control#saving-mobile-data). `photos` is the folder for the [photos of the phone](/systems/android#photos-of-the-phone), and empty if they stay where they are.

Secrets only go in this direction. For a location that exists, an empty secret means that the old one stays. `login` is the number of a finished login in the browser. What came out of it goes before everything in the form.

The stored login only belongs to the server it was entered for. If the address or the user changes, an empty secret is refused with `login-again`, and nothing is sent to the new address.

| `provider` | `options` | `secrets` |
|---|---|---|
| `webdav` | `address`, `user` | `password` |
| `sftp` | `host`, `port`, `user`, `folder`, `fingerprint` | `password`, or `key` and `passphrase` |
| `ftp` | `host`, `port`, `user`, `folder`, `encryption`: `asked`, `always` or `none` | `password` |
| `smb` | `host`, `port`, `share`, `user`, `folder`, `encryption`: `offered` or `always` | `password` |
| `s3` | `address`, `region`, `bucket`, `folder`, `style`, `user` | `password` |
| `azure` | `account`, `container`, `folder`, `address` | `password` |
| `gcs` | `bucket`, `folder`, `address` | `password` |
| `swift` | `address`, `user`, `domain`, `project`, `container`, `folder` | `password` |
| `seafile` | `address`, `user`, `library`, `folder` | `password` |
| `koofr` | `address`, `user`, `folder` | `password` |
| `pcloud` | `region`, `user`, `folder` | `password` |
| `local` | `folder`, the whole path | |
| `dropbox`, `googledrive`, `onedrive` | `client`, `folder`. For a library of SharePoint, `onedrive` with its address in `site` | `client`, only for Google. The lasting key comes from the login. |

## Encrypted folders

Every form can have the secret `vault`, the password of an encrypted folder. The location then has the option `vault` with its format, `cryptomator` or `rclone`. Without it, a new one is `cryptomator`, and one that is changed keeps its format and its settings. The option stays when the password gets lost.

Only the format of rclone has more:

| Name | |
|---|---|
| `vaultSalt` | A secret: the second password. Whoever sends a new `vault` has to send this one again as well, otherwise there is none from then on. |
| `vaultNames` | `obfuscate` if the names are only obfuscated, `off` if the names of files are not encrypted |
| `vaultFolders` | `off` if only the names of folders are not encrypted |
| `vaultEncoding` | `base64` if the names are not written in `base32` |
| `vaultSuffix` | The ending of files whose names are not encrypted. `.bin` without it, and `none` for no ending |

| `code` | Means |
|---|---|
| `vault-password` | The password is wrong or missing. The login of the server was fine, otherwise it is `login`. |
| `vault-empty` | The folder is empty. Ask the person, and then call `vault.create` with the same form. For rclone, an empty folder stays like this, so do not call `location.test` after it. |
| `vault-missing` | There is something else in this folder, and no vault |
| `vault-unusable` | It is an encrypted folder that Mountli cannot open or may not create. The message says why. |
| `damaged` | The content of a file or folder is not what somebody with the password has written |

## A file with all locations

```json
{
  "mountli": 1,
  "locations": [{ "name": "Cloud", "provider": "webdav", "options": {}, "readOnly": false, "limit": 20000000000, "never": [], "everything": false }],
  "logins": "9f2c…"
}
```

`logins` is only there if somebody has asked for it. [How it is encrypted](/security#a-file-for-another-computer). The web server refuses `locations.export` with a password, so that no browser can take the logins away. The app has a call of its own, `locations.save`, which writes the file itself and answers with its place.

| `code` | Means |
|---|---|
| `file-unknown` | This is no file of Mountli, or it is damaged |
| `file-newer` | A newer Mountli has written it |
| `file-password` | The logins are in it. Ask for the password. |
| `file-password-wrong` | The wrong password, or somebody has changed the file |
| `file-password-short` | A new password needs at least 10 signs |
| `pattern` | One of the names in `never` does not work. The message says why. |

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
  "options": { "address": "https://cloud.example.ch", "preset": "nextcloud" },
  "readOnly": false,
  "never": ["node_modules"],
  "everything": false,
  "saveMoney": true,
  "photos": "",
  "folder": "/home/anna/Mountli/Nextcloud",
  "paused": false,
  "problem": null,
  "place": "sending",
  "waiting": { "changes": 2, "bytes": 214000000, "saving": false },
  "conflicts": [{ "id": 12, "mine": "Plan (from this device, 1 Jan).dwg", "other": "Plan.dwg", "at": 1798761600 }],
  "refused": [{ "name": "Film.mov", "reason": "The storage is full." }],
  "missing": [],
  "shared": [{ "name": "/Offer.docx", "who": "ben" }],
  "deletions": 0,
  "unreachableSince": null,
  "space": { "used": 3200000000, "limit": 20000000000 },
  "activity": [
    { "name": "Offer.docx", "kind": "file", "place": "sending", "event": "sending", "percent": 64 }
  ],
  "kept": [{ "id": 7, "name": "Meeting notes", "kind": "folder" }]
}
```

- `provider` is `webdav`, `sftp`, `ftp`, `smb`, `s3`, `azure`, `gcs`, `swift`, `seafile`, `koofr`, `pcloud`, `dropbox`, `googledrive`, `onedrive` or `local`.
- `place` is where the files are: `both`, `sending`, `server`, `conflict` or `unreachable`. The interface draws it as [two dots](/guide/two-dots).
- `folder` is where it is on this device, `null` if the system shows it in another way.
- `problem` is what keeps the whole location from working, `refused` single changes that the server does not take, and `missing` files that should always be on this device and cannot be fetched. `shared` are documents that are [open here and somewhere else](/guide/locks), each with its `name` and `who` has it open there.
- `deletions` is not zero when so many files were deleted that a person has to agree first.
- `kind` is `file`, `folder` or `image`.
- Sizes are in bytes, times in seconds since 1970.

| `event` | Also has |
|---|---|
| `sending` | `percent` |
| `queued`, `listed` | `bytes` |
| `saved` | `at`, `files` |
| `opened` | `at` |
| `changed`, `held` | nothing |

The engine sends facts, never sentences. The words are in the interface, one file for each [language](./interface#languages). Only problems come as English sentences, and the interface translates those as well.

## Problems

```json
{ "code": "in-use", "message": "Mountli is already running with this data. Close it there first.", "detail": null }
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
| `unknown` | There is no location or file like this |
| `vault` | The logins cannot be opened |
| `system` | The system cannot show the folder |
| `waiting` | Some changes are not on the server yet. Also new names, new folders and deletions count. |
| `login` | The server does not accept the login |
| `address` | The address or another entry of the form is wrong |
| `fingerprint` | The server shows an unknown key. `detail` has it, and a form that contains it accepts it |
| `absent`, `exists`, `changed`, `refused`, `full`, `unreachable`, `here` | What the storage said, see [Write a provider](./providers#what-an-error-has-to-say) |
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
| `GET /api/session` | Whether this browser is signed in, and whether there is a password. The only answer without a session. |
| `POST /api/session` | Trades `{ "secret": "…" }` from the address, or `{ "password": "…" }`, for a cookie |
| `DELETE /api/session` | Signs out |
| `GET /api/sessions` | Every browser that is signed in |
| `DELETE /api/sessions/<id>` | Signs one of them out. Without `<id>`, all others. |
| `POST /api/call/<name>` | A call, with the parameters as the body |
| `GET /api/files/<location>/<file>` | The content of a file as a download. Takes one `Range`. With `?show=true`, in a form that the page can show, or `415`. |
| `PUT /api/files/<location>/<folder>?name=…` | A new file with the body as its content. If there is one with this name, the answer is `409`, except with `&there=replace` or `&there=both`. `X-Modified` is its time in seconds since 1970. |

A request without a session gets `401`, one from another page or to another name `403`, wrong parameters `400`, something unknown `404`, and too many wrong passwords `429`. An upload becomes a file when all of it has arrived, and goes to the server [like every other save](./saving). This is not a public interface: it can change with every version.
