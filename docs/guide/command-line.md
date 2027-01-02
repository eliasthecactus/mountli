# Command line

<Status is="works" />

```
mountli <COMMAND>
```

## `mountli status`

Shows your locations and what is on its way.

| Option | |
|---|---|
| `--json` | Prints JSON, for scripts |
| `--examples` | Uses made-up locations and stores nothing |
| `--dir <FOLDER>` | Uses this folder for Mountli’s data. The variable `MOUNTLI_DIR` does the same. |

The JSON is a list with the fields described under [Calls of the engine](/develop/calls#location).

## `mountli add` {#mountli-add}

Adds a location. The first word is its name, the second one the kind of storage, and the rest says how to reach it.

```bash
mountli add Cloud webdav address=https://cloud.example.ch/remote.php/dav/files/anna user=anna
mountli add Server sftp host=server.example.ch user=anna folder=/srv/files
mountli add NAS smb host=nas.local share=photos user=anna
mountli add Backups s3 address=https://s3.example.ch bucket=backups user=ACCESSKEY
```

Mountli asks for the password and does not show it. A script can set the variable `MOUNTLI_PASSWORD` instead. Never write a password as part of the command, because everybody on the computer can see running commands.

Mountli tries the location before it adds it. For an SFTP server that it does not know yet, it shows the key of the server and asks whether it is the right one.

| Option | |
|---|---|
| `--browser` | Sign in with the browser |
| `key=~/.ssh/id_ed25519` | For SFTP: reads the key from this file. The password is then the one of the key. |
| `--vault open` | The folder is [encrypted](/storage/encrypted). Mountli asks for its password as well, or takes it from the variable `MOUNTLI_VAULT_PASSWORD`. |
| `--vault create` | Makes an encrypted folder out of an empty one |
| `vault=rclone` | The encrypted folder has the [format of rclone](/storage/encrypted#the-format-of-rclone). Mountli also asks for the second password, or takes it from `MOUNTLI_VAULT_SALT`. [Its other settings](/develop/calls#encrypted-folders) |
| `--never node_modules` | Never upload files and folders with this name. Can be given more than once. [Patterns](./control#names-that-are-never-uploaded) |
| `--everything` | Keep all files on this device as well |
| `--save-money` | Changes wait for a network that costs nothing. [What counts](./control#saving-mobile-data) |
| `--read-only` | Never change anything on the server |
| `--untested` | Add it without trying whether it works |

[All names for `name=value`](/develop/calls#form)

With `--browser`, you sign in on the page of the service instead. Mountli prints an address and waits:

```bash
mountli add Cloud webdav address=https://cloud.example.ch --browser
mountli add Drive onedrive client=<your client ID> --browser
mountli add Team onedrive client=<your client ID> site=https://contoso.sharepoint.com/sites/Team --browser
```

For a Nextcloud, the browser can be on any device, which is handy for a server. For Dropbox, Google Drive and OneDrive, it has to be on the same computer.

## `mountli remove`

Removes a location from this device. The files on the server stay. If changes are not on the server yet, Mountli refuses. With `--force`, they are lost.

## `mountli export` and `mountli import` {#export}

Writes all locations into a file, and adds them on [another computer](./control#another-computer).

```bash
mountli export --logins locations.json
mountli import locations.json
```

With `--logins`, the logins are in the file as well, encrypted with a password. Mountli asks for it, or takes it from the variable `MOUNTLI_FILE_PASSWORD`. `export` never writes over a file that exists, and `import` skips what is there already.

## `mountli run`

Shows all locations as folders until you press Ctrl+C, without a window. This is for servers, and for [a start before anybody logs in](/systems/linux#without-a-desktop).

## `mountli serve`

Opens Mountli in a browser on this computer, and shows the folders like `run`. Without more options, it accepts nobody from outside. [More about the web client](/web-client/)

| Option | |
|---|---|
| `--port <PORT>` | The port to listen on, 8717 if you name none. `0` takes any free one. |
| `--no-folders` | Only the interface |
| `--only <NAME>` | Shows only this location, can be given more than once |
| `--read-only` | Nothing can be changed in the browser |
| `--examples`, `--dir` | As above |

For other devices, there are `--address`, `--listen`, `--certificate`, `--key` and `--proxy`. [Run it on a server](/web-client/server)

## `mountli password`

Sets the password with which other devices get into the web client. It needs at least 12 characters. Mountli asks for it twice. In a script, it reads one line from its input. Who is signed in has to sign in again.

## `mountli mount` {#mount}

Shows a WebDAV server as a folder without adding it as a location. Only on Linux and Windows. What you change in the folder goes to the server. It stays until you press Ctrl+C.

```
mountli mount https://cloud.example.ch/remote.php/dav/files/anna ~/Cloud --user anna
```

The folder has to be empty. The password comes from the variable `MOUNTLI_PASSWORD`, so that it does not end up in the list of running programs.

If Mountli was ended by force, `mountli unmount ~/Cloud` takes the folder away. Starting `mount` again does the same.

## Where the data is

| | |
|---|---|
| Mac | `~/Library/Application Support/ch.benavo.mountli` |
| Windows | `%APPDATA%\ch.benavo.mountli` |
| Linux | `~/.local/share/ch.benavo.mountli` |

Only one process can use this folder at a time. If the app is open, a command says so and ends. Later, commands will talk to the running Mountli instead.

## Without a safe for keys

Mountli keeps the key for your logins in the safe of the system. A server without a desktop usually has none. Name a file for the key there, which only your user can read:

```bash
export MOUNTLI_KEY_FILE=~/.config/mountli.key
```

Mountli creates the file. Whoever has this file and the data of Mountli can read your logins, so keep it out of backups that others can see.

## What it logs

`MOUNTLI_LOG` sets how much is written to the terminal: `error`, `warn` (the usual), `info` or `debug`. File names, addresses and logins never appear there.

## Exit codes

`0` means success, `1` that something went wrong, with the reason on the error output, and `2` that a command was not understood.
