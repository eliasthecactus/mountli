# SFTP

<Status is="planned" in="0.1" />

If you can reach a server with SSH, Mountli can show its files. Nothing has to be installed there.

## What you need

- The address, and the port if it is not 22
- A user name, with a password or a key
- The folder to show. If you name none, it is your home folder.

Keys in the formats of OpenSSH and PuTTY work, and so does the SSH agent of your computer. Mountli also reads the entries in your `~/.ssh/config`.

## The key of the server

At the first connection, Mountli shows the fingerprint of the server. Compare it with the one the server prints:

```bash
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
```

If the key is different one day, Mountli stops and asks. Either the server was set up again, or somebody is in between.

## How a file is replaced

1. The new version is written next to the old one, under a name that starts with `.mountli-`.
2. Its size is compared. If the server allows commands, its checksum too.
3. Mountli looks once more whether the old file is unchanged.
4. The new one takes its place in one step. OpenSSH supports this. On a server that does not, Mountli tells you when you add the location.

SFTP has no way to say “only if nobody changed it”, so a tiny gap remains between steps 3 and 4.

If a transfer is interrupted, a `.mountli-` file can stay behind. Mountli removes its own ones the next time it connects.
