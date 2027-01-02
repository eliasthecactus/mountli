# How your data is protected

<Status is="works" />

## In short

- Your files go directly from your device to your storage. Mountli has no server that could read them, lose them or be broken into.
- Mountli sends nothing about you: no statistics, no crash reports, no check whether you exist.
- Logins are encrypted on your device, and the interface never sees them.
- Everything is open, so nobody has to believe this. [What open source means here](/project/open-source)

## Your logins

All logins are in one encrypted file, the vault. It is encrypted with XChaCha20-Poly1305, which also notices every change to the file.

| | Where the key for it is |
|---|---|
| Mac, iPhone, iPad | The keychain |
| Windows | The Credential Manager |
| Linux | The Secret Service, for example the keyring of GNOME or the wallet of KDE |
| Android | A file in the private folder of the app. Other apps cannot read it, Android encrypts it with the whole device, and it is in no backup. |
| A server without a safe | [A file that you name](/guide/command-line#without-a-safe-for-keys) |

That way, your folders are there after you log in, without another password. A master password, Touch ID, Face ID and Windows Hello are not built yet.

On the iPhone, the extension for the Files app needs the logins as well. The app gives them to it through a part of the keychain that only these two can open.

**A login stays with its server.** If you change the address or the user of a location, Mountli asks for the password again. Otherwise, whoever can change an address could send your password to a server of their own.

### Signing in with the browser

With Nextcloud, Dropbox, Google Drive and OneDrive, you sign in on their own page. Mountli never sees your password.

- **The result stays in the engine.** The interface only gets a number. With it, a location can use the login, but nobody can read it.
- **Nobody else can finish your login.** Mountli uses PKCE with SHA-256 and a random value that has to come back. An answer without it changes nothing.
- **Mountli listens only to your own computer.** For Dropbox, Google Drive and OneDrive, it waits at `127.0.0.1` for at most 10 minutes, takes one valid answer, and closes. The page that you see there is always the same and repeats nothing from the request.
- **You only land on the right page.** The addresses of the three services are fixed and use `https`. The page of a Nextcloud must belong to the server that you typed, and so must the address at which Mountli asks for the answer. `http` is only used if you typed it yourself.
- **The window cannot open any address it likes.** In the app, it names the number of the login, and the engine knows the address.
- **Mountli asks for little.** It wants to read and write files, and nothing else. You can withdraw the permission in your account at any time.

If you enter a key of your own app, its secret goes into the vault as well.

### A file for another computer

[This file](/guide/control#another-computer) only has the logins in it if you ask for that. Argon2id makes a key out of your password, with 64 MB of memory and a salt of its own, so that nobody can try out many passwords quickly. The logins are then encrypted with XChaCha20-Poly1305. The list of the locations is not secret, but it is protected as well: if somebody writes another address into it, the logins do not open any more. Otherwise, your password would go to a server of theirs.

The interface in a browser cannot ask for a file with logins. A browser that somebody has left open must not give all of them away.

## What Mountli trusts

| | Trusted | Why |
|---|---|---|
| Your operating system and your user account | Yes | Somebody who controls them can read your open files anyway |
| The engine | Yes | It holds the logins. It is small on purpose, and has no window. |
| The interface | Little | It shows names that come from elsewhere. It can only use the calls of the engine, and learns *that* there is a password, never which. |
| Your storage | For the content of your files | It can see and change what you store there. [Encrypted folders](/storage/encrypted) take that away. |
| File names, certificates and answers from servers | No | They are checked before they are used |
| The network | No | Connections are encrypted, and a changed key or certificate stops everything |

### A server that is broken or hostile

A server can answer anything. Mountli therefore has limits that no honest server reaches:

- **Deleting stays inside.** Somebody else can put a link into a shared folder. Only the link is moved or deleted, or Mountli refuses. This is tried with OpenSSH, two FTP servers and several versions of Samba on every change. One gap stays with Samba before 4.22: somebody who replaces a folder with a link in the moment between the last look and the deletion cannot be noticed.
- **Nothing has no end.** A folder has at most a million files, its list takes at most 15 minutes, and what should stay on this device goes at most 100 folders deep.
- **A wrong size stops one file**, and not the others.
- **A server cannot send Mountli anywhere it likes.** It follows to another address only over HTTPS, and within the same server also without it. A connection with HTTPS never goes on without.
- **Keys stay with their service.** The key of Dropbox, Google Drive, OneDrive and SharePoint only goes to addresses of that service, whatever an answer says.

## What it cannot protect

- A device on which somebody else has your account, or on which malware runs
- Files that you have opened: programs put copies in places Mountli does not know
- Metadata: your storage sees when you connect, from where, and what you fetch

## Rules for the code

- Logs contain no file names, addresses or logins.
- A deletion of more than 50 files at once waits until you agree. A folder that is suddenly empty gets a second look before Mountli believes it.
- `unsafe` code is refused by the compiler. The few places that talk to a system directly allow it for themselves and explain why.
- Every change is checked for known holes in libraries, for secrets, and by CodeQL.

## Report a problem

Please do not write about it in public. Use [private reporting on GitHub](https://github.com/eliasthecactus/mountli/security/advisories/new), or write to [mail@benavo.ch](mailto:mail@benavo.ch).

Say what somebody could do with the problem, and how to see it. Please leave out real logins and names. You are credited, unless you prefer not to be. Mountli is a free project made in spare time, so there is no promised time for an answer and no reward.
