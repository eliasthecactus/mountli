# Moving from rclone

<Status is="planned" in="0.1" />

Mountli reads your `rclone.conf` and offers what it can use. Your rclone setup is not changed, and both can work side by side.

## How it goes

1. Choose **Add a location**, then **Import from rclone**.
2. Mountli looks in the usual place. You can also pick a file.
3. If the file is protected with a password, Mountli asks for it.
4. Choose which entries you want. Each one is tested like a new location.

## What can be imported

| In rclone | In Mountli |
|---|---|
| `webdav`, `sftp`, `ftp`, `smb`, `s3`, `azureblob`, `google cloud storage`, `swift`, `seafile`, `koofr`, `pcloud` | From release 0.1 |
| `drive`, `onedrive`, `dropbox` | From release 0.4 |
| `crypt` | From release 0.5 |
| `alias` | Becomes the location it points to |
| `union`, `chunker`, `compress`, `cache` and others | Not planned |

Permissions for cloud accounts belong to the app they were given to, so you log in once more.

## Why not rclone itself?

rclone is excellent and knows over 70 services. Two things speak against building it into Mountli: it is too big for the part of an iPhone app that serves files, and it has no common way to say “replace this only if nobody changed it”. [The decision in detail](/project/decisions#own-providers-instead-of-rclone)
