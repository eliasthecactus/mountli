# How your data is protected

<Status is="partly">

The rules for the interface and the local web server are in place. The vault comes with the first providers, in release 0.1.

</Status>

## In short

- Your files go directly from your device to your storage. Mountli has no server that could read them, lose them or be broken into.
- Mountli sends nothing about you: no statistics, no crash reports, no check whether you exist.
- Logins are encrypted on your device, and the interface never sees them.
- Everything is open, so nobody has to believe this. [What open source means here](/project/open-source)

## Your logins

All logins are in one encrypted file, the vault, with the design and the code of [Postern](https://eliasthecactus.github.io/postern/vault-file): XChaCha20-Poly1305 for the content and Argon2id for a password.

Its key is in the safe of your system: Keychain, Windows Credential Manager, Secret Service or Android Keystore. That way, your folders are there after you log in, without another password. If you want, a master password, Touch ID, Face ID or Windows Hello protects changes and exports.

### Signing in with the browser

With Nextcloud, Dropbox, Google Drive and OneDrive, you sign in on their own page. Mountli never sees your password.

- **The result stays in the engine.** The interface only gets a number. With it, a location can use the login, but nobody can read it.
- **Nobody else can finish your login.** Mountli uses PKCE with SHA-256 and a random value that has to come back. An answer without it changes nothing.
- **Mountli listens only to your own computer.** For Dropbox, Google Drive and OneDrive, it waits at `127.0.0.1` for at most 10 minutes, takes one valid answer, and closes. The page that you see there is always the same and repeats nothing from the request.
- **You only land on the right page.** The addresses of the three services are fixed and use `https`. The page of a Nextcloud must belong to the server that you typed, and so must the address at which Mountli asks for the answer. `http` is only used if you typed it yourself.
- **The window cannot open any address it likes.** In the app, it names the number of the login, and the engine knows the address.
- **Mountli asks for little.** It wants to read and write files, and nothing else. You can withdraw the permission in your account at any time.

If you enter a key of your own app, its secret goes into the vault as well.

## What Mountli trusts

| | Trusted | Why |
|---|---|---|
| Your operating system and your user account | Yes | Somebody who controls them can read your open files anyway |
| The engine | Yes | It holds the logins. It is small on purpose, and has no window. |
| The interface | Little | It shows names that come from elsewhere. It can only use the calls of the engine, and learns *that* there is a password, never which. |
| Your storage | For the content of your files | It can see and change what you store there. [Encrypted folders](/storage/encrypted) take that away. |
| File names, certificates and answers from servers | No | They are checked before they are used |
| The network | No | Connections are encrypted, and a changed key or certificate stops everything |

## What it cannot protect

- A device on which somebody else has your account, or on which malware runs
- Files that you have opened: programs put copies in places Mountli does not know
- Metadata: your storage sees when you connect, from where, and what you fetch

## Rules for the code

- Logs contain no file names, addresses or logins.
- A deletion of more than 50 files at once waits until you agree. A server that suddenly shows an empty folder is treated as a fault, not as a deletion.
- `unsafe` code is refused by the compiler. The few places that talk to a system directly allow it for themselves and explain why.
- Every change is checked for known holes in libraries, for secrets, and by CodeQL.

## Report a problem

Please do not write about it in public. Use [private reporting on GitHub](https://github.com/eliasthecactus/mountli/security/advisories/new), or write to [mail@benavo.ch](mailto:mail@benavo.ch).

Say what somebody could do with the problem, and how to see it. Please leave out real logins and names. You are credited, unless you prefer not to be. Mountli is a free project made in spare time, so there is no promised time for an answer and no reward.
