# Storage compared

<Status is="planned">

Providers are built after mounting is proven. This page describes what each one will do.

</Status>

Mountli starts with three kinds of storage and does them properly. They cover Nextcloud, almost every server and NAS, and most object storage.

| Storage | Release | You need |
|---|---|---|
| [Nextcloud, ownCloud, WebDAV](./webdav) | 0.1 | Address, user name, app password |
| [SFTP](./sftp) | 0.1 | Any server you reach with SSH |
| [S3 and compatible](./s3) | 0.1 | Bucket and access key |
| [OneDrive, Google Drive, Dropbox](./cloud-accounts) | 0.4 | Your account |
| [Encrypted folders](./encrypted) | 0.4 | A password. Works over all of the above |
| Azure, Google Cloud Storage, B2, pCloud, SMB | on demand | [Say that you need it](https://github.com/eliasthecactus/mountli/issues) |

## What protects a newer file

The dangerous moment is when Mountli replaces a file that somebody else has just changed. How well this is prevented depends on what the storage offers:

| Storage | Protection |
|---|---|
| WebDAV, S3, OneDrive | **By the server.** It refuses to replace the file if it has changed. |
| Dropbox | **By the server.** Dropbox offers it, the library Mountli uses does not yet. This gets added first. |
| SFTP | **By a look right before.** Then the new file takes the old one’s place in one step. A tiny gap remains. |
| Google Drive | **By a look right before.** The file is updated in place, so Drive still has the older version. |

Mountli tests this when you add a location, instead of believing what the server says about itself. If the protection is weaker than usual, it tells you before you finish.

## What all of them can do

Every provider has to pass [the same tests](/develop/providers#the-tests) before it is offered: replacing, renaming, moving, odd names, big files, interrupted transfers and conflicts.
