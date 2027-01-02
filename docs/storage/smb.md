# Network shares (SMB)

<Status is="works" />

Almost every NAS and every Windows computer can share folders in this way. Windows calls it a network drive, and a Mac finds it under **Connect to Server**. Nothing has to be installed on the server. The tests run against Samba, which is in most NAS devices, and against Windows itself. They were also tried once with the file sharing of macOS 15. A Mac does not say when somebody else changes something, so Mountli notices it a little later.

If your NAS offers Nextcloud or WebDAV as well, compare the two: [what is better for what](#smb-or-webdav).

## What you need

- The address of the server, such as `nas.local` or `192.168.1.20`
- The name of the shared folder. **If you do not know it, leave it empty.** Mountli then says which ones there are.
- User name and password. In a company, put the domain in front of the name: `OFFICE\anna`

## Only at home, or through a VPN

SMB is made for your own network. Do not open it to the internet: it is a favourite target of attacks, and most providers block it. From elsewhere, use a VPN such as WireGuard or Tailscale.

As soon as you are signed in, every message carries a signature, so nobody can change anything on the way. Only folders that are open to everybody do not have that. Encryption depends on the server:

| Choice | |
|---|---|
| **If the server offers it** | The usual way |
| **Always** | Mountli refuses a connection without encryption. It needs SMB 3, which Windows has had since 2012 and Samba since version 4. |

The first version, SMB 1, is not supported. It has been unsafe for many years.

## How a file is replaced

1. The new version is written next to the old one, under a hidden name that starts with `.mountli-`. It gets the permissions of the old one first.
2. Its size is compared with yours.
3. Mountli looks once more whether the old file is unchanged.
4. The new one takes its place in one step.

What a share keeps beside the content stays with the file: the coloured tags of Finder, and the day on which the file was made.

If somebody has the file open for reading, such as a film, they can go on. If a program like Word keeps the file for itself, the server refuses the change. Mountli then says “somebody else has this file open”, keeps your version, and tries again later.

## What to know

- **Changes** are recognised by size and time. If the folder of your location is itself a link on the server, Samba 4.19 does not tell Mountli what others change there. Mountli then finds it the next time that it looks by itself.
- **Files that Windows protects**, such as the recycle bin of a disk, are left out.
- **Links on the server** look like ordinary files and folders, as Samba does not always say that they are links. Before Mountli moves or deletes something, it finds out whether the server means a link, and then only the link moves or goes, and not what it leads to. With Samba before 4.22, which many a NAS has, the server itself cannot do this for most links. Then Mountli says so and changes nothing, and the link has to be changed on the server.
- **Windows** shows what a junction leads to. It expects every computer to follow a symbolic link by itself, which Mountli does not do, so those are not shown.
- **A link that leads nowhere** is not shown by Samba at all. A folder with one in it loses everything else when you delete it, and then stays, and Mountli says that something is in it that the server does not show.
- **Names** with signs that Windows does not allow, such as `?` or `:`, are stored in the same way as by a Mac. Both show them correctly.
- **Folders that lead to another server** (DFS) work if your location begins there. Mountli does not follow such a folder in the middle, because it would have to show your password to a server that you have not named.
- **Without a password**, leave the user name empty. That works for folders that are open to everybody.

## SMB or WebDAV? {#smb-or-webdav}

| | SMB | WebDAV or Nextcloud |
|---|---|---|
| In your own network | Fast, also with many small files | Good |
| From elsewhere | Only through a VPN | Yes, with HTTPS |
| Two people save the same file | A look right before. A tiny gap remains. | Nextcloud refuses to replace a newer file by itself |
| Earlier versions | Not in Mountli | With Nextcloud |

## On the command line

```bash
mountli add NAS smb host=nas.local share=photos user=anna
```
