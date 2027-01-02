# FTP

<Status is="works" />

For older web hosting and devices that offer nothing else. If your server also speaks [SFTP](./sftp), use that. The tests run against vsftpd and ProFTPD.

## What you need

- The address, and the port if it is not 21
- User name and password
- The folder to show. On web hosting, it is often `/public_html` or `/www`.

## Encryption

| Choice | |
|---|---|
| **Ask the server for it** | The usual way, also called explicit FTPS or FTPES. If the server refuses, Mountli stops. It never goes on without encryption in silence. |
| **From the first byte** | Implicit FTPS, usually port 990 |
| **None** | Everybody on the way can read your password and your files. Only for your own network. |

## How a file is replaced

The same way as with SFTP: the new version is written under a hidden name, its size is compared, Mountli looks once more whether the old one is unchanged, and the new one takes its place.

Some servers refuse to put a file in the place of another. Then Mountli gives the old one a hidden name first, and brings it back if the next step fails.

## What to know

- FTP says little about a file. Changes are recognised by size and time.
- Mountli uses a few connections at the same time. If your server allows only one, folders open slowly while something is being sent.
- If you delete a link to a folder, only the link goes, and what it leads to stays. Some servers do not show links at all. Then a folder with one in it cannot be deleted completely, and Mountli says that it is not empty.
- A very old server without the command `MLSD` gives its times without seconds or years. Changes are noticed a bit later there.

## On the command line

```bash
mountli add Website ftp host=ftp.example.ch user=anna folder=/www encryption=asked
```
