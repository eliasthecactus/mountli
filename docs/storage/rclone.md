# Moving from rclone

<Status is="works" />

Mountli reads your `rclone.conf` and offers what it can use. Your rclone setup is not changed, and both can work side by side. [How it goes, step by step](/guide/switch#rclone)

## What can be taken over

| In rclone | In Mountli |
|---|---|
| `webdav`, `sftp`, `ftp`, `smb`, `s3`, `azureblob`, `google cloud storage`, `swift`, `seafile`, `koofr`, `pcloud` | Yes. What rclone does not write into its file, you add in the form |
| `drive`, `onedrive`, `dropbox` | Yes, and you sign in again with the browser |
| `crypt` | Yes, together with the storage that it lies in, if that one is in the same file. [Which settings](./encrypted#the-format-of-rclone) |
| `alias`, `union`, `chunker`, `compress`, `cache` and others | Not planned |

Mountli names every entry that it leaves out.

Permissions for cloud accounts belong to the app they were given to. That is why you have to sign in once more.

## Why not rclone itself?

rclone is excellent and knows over 70 services. Two things speak against building it into Mountli: it is too big for the part of an iPhone app that serves files, and it has no common way to say “replace this only if nobody changed it”. [The decision in detail](/project/decisions#own-providers-instead-of-rclone)
