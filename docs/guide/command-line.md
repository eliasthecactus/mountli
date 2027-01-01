# Command line

<Status is="works">

`status` and `serve` work today, and `mount` as a first try on Linux and Windows. Adding locations follows with release 0.1.

</Status>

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

## `mountli serve`

Opens Mountli in a browser on this computer. It accepts nobody from outside. [More about the web client](/web-client/)

| Option | |
|---|---|
| `--port <PORT>` | The port to listen on, 8717 if you name none. `0` takes any free one. |
| `--examples`, `--dir` | As above |

## `mountli mount` {#mount}

Shows a WebDAV server as a folder, to try whether this works on your system. Only on Linux and Windows. What you change in the folder goes to the server. It stays until you press Ctrl+C.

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

Only one process can use this folder at a time. If the app is open, a command says so and ends. From release 0.1 on, commands talk to the running Mountli instead.

## What it logs

`MOUNTLI_LOG` sets how much is written to the terminal: `error`, `warn` (the usual), `info` or `debug`. File names, addresses and logins never appear there.

## Exit codes

`0` means success, `1` that something went wrong, with the reason on the error output, and `2` that a command was not understood.
