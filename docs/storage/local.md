# Folder of this computer

<Status is="works" />

Any folder that your computer can open already can be a location as well. Your files stay ordinary files in an ordinary folder.

## What it is good for

- **A disk that you plug in.** Photos that you used last stay on your computer as [local copies](/guide/two-dots), and changes wait in the [outbox](/develop/saving) until the disk is back.
- **Encrypted folders that another program keeps in step.** The folder of Syncthing, iCloud Drive, Proton Drive or Mega contains a vault of [Cryptomator](./encrypted), and Mountli shows what is in it.
- **A share that the system has connected**, for example with NFS, which Mountli does not speak itself.

## Set it up

Choose **Folder of this computer**, and enter the whole path:

| | Example |
|---|---|
| Mac | `/Volumes/Backup/Photos` or `~/Sync/Vault` |
| Linux | `/mnt/disk/photos` |
| Windows | `D:\Photos` |

On the command line:

```bash
mountli add Backup local folder=/Volumes/Backup/Photos
```

macOS asks once whether Mountli may open files on an external disk, or in Documents, on the Desktop or in Downloads.

## Good to know

- **A disk that is not connected** counts as a server that cannot be reached. Nothing disappears, and what you change meanwhile waits.
- **On Linux**, the folder for a disk is often still there without the disk, and empty. Choose a folder *on* the disk and not the one that it is connected to. Then Mountli notices it.
- **Not a folder with Mountli in it.** In your home folder, Mountli would find its own locations again, and with "Keep everything" it would copy them into themselves.
- **Links** lead to what is behind them. Deleting a link never deletes that.
- **Other programs** may change the files at any time. Mountli compares before every save, and looks again at the folders in use every 20 seconds.
- **Not in a browser.** Somebody who signs in to the [web client](/web-client/) from another device cannot add a folder of the server, because that would open the whole computer. Do it on the server itself.
- **Not on a phone**, where no app sees the folders of the others.

