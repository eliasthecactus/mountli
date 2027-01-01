# What others change

<Status is="works" />

Somebody else puts a file into a folder that you have open. How soon you see it depends on what the server can do.

| | How Mountli learns of it | You see it after |
|---|---|---|
| Nextcloud with its [push service](https://apps.nextcloud.com/apps/notify_push) | The server says it | about 2 seconds |
| Nextcloud and ownCloud without it | One short question every 15 seconds, which covers all folders at once | up to 15 seconds |
| Network shares (SMB) | The server says it, with the name of the folder | about 2 seconds |
| Dropbox | The server says it, with the name of the folder | about 2 seconds |
| Google Drive, OneDrive | One short question every 15 seconds, which covers everything at once | up to 15 seconds |
| Everything else: SFTP, FTP, S3 and other WebDAV | Mountli looks again at the folders you used last, every 20 seconds | up to 40 seconds |

This is for Finder and Explorer, which never ask twice by themselves. On Linux and Android, in the app and in the browser, a folder is current whenever you open it.

## Good to know

- **Nothing to set up.** Mountli finds out by itself what a server can do. If the push service of a Nextcloud cannot be reached from outside, which happens often, it asks instead.
- **Less work for the server.** One short question takes the place of looking into a dozen folders, so a server at home can sleep more.
- **A NAS and its own programs:** the server for network shares often only knows what happens through itself. If a program on the NAS writes a file, or somebody uses another way in, it may say nothing. So Mountli keeps looking every 20 seconds there as well.
- **Your password** only goes to the push service if it is on the same server and the connection is encrypted like the one for your files.
- **Encrypted folders:** the server says that something has changed, but the names mean nothing to it. Mountli then looks at the folders in use.

