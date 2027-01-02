# SFTP

<Status is="works" />

If you can reach a server with SSH, Mountli can show its files. Nothing has to be installed there. The tests run against OpenSSH.

## What you need

- The address, and the port if it is not 22
- A user name, with a password or a private key
- The folder to show. If you name none, it is your home folder.

A key in the format of OpenSSH works, with or without a password of its own. Paste the whole text, from `-----BEGIN` to `-----END`. The SSH agent, hardware keys and the entries in your `~/.ssh/config` are not used yet.

## The key of the server

At the first connection, Mountli shows the fingerprint of the server. Compare it with the one the server prints:

```bash
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
```

If the key is different one day, Mountli stops and asks. Either the server was set up again, or somebody is in between.

## How a file is replaced

1. The new version is written next to the old one, under a hidden name that starts with `.mountli-`.
2. Its size is compared with yours.
3. Mountli looks once more whether the old file is unchanged.
4. The new one takes its place in one step, and gets the permissions of the old one.

SFTP has no way to say “only if nobody changed it”, so a tiny gap remains between steps 3 and 4.

If a transfer is interrupted, a `.mountli-` file can stay behind. Mountli never shows it and removes it later.

## What to know

- **Links** are shown as what they lead to. A link that leads nowhere is left out, and so is one that leads back to a folder around it. If you delete a link, only the link goes, and what it leads to stays.
- **Changes** are recognised by size and time. A program on the server that changes a file without changing either of them stays unnoticed.

## On the command line

```bash
mountli add NAS sftp host=nas.example.ch user=anna folder=/volume1/photos
```
