# Storage compared

<Status is="works">

Adding a location works in the app and on the [command line](/guide/command-line#mountli-add). The table says what has been tried with which server.

</Status>

Mountli speaks the languages of storage. Most services use one of them, so the form for a new location knows many names and fills in the address for you.

| Storage | You need | Tried with |
|---|---|---|
| [Nextcloud, ownCloud, WebDAV](./webdav) | Address, user name, app password | Nextcloud, Apache |
| [SFTP](./sftp) | Any server you reach with SSH | OpenSSH |
| [Network shares (SMB)](./smb) | Server, shared folder, user name, password | Samba, Windows |
| [FTP](./ftp) | Address, user name, password | vsftpd, ProFTPD |
| [S3 and compatible](./s3) | Bucket and access key | RustFS, SeaweedFS |
| [Azure Blob Storage](./more#azure-blob-storage) | Container, and a key or SAS token | Azurite, the server of Microsoft for tests |
| [Google Cloud Storage](./more#google-cloud-storage) | Bucket and a service account | fake-gcs-server, a replica |
| [OpenStack Swift](./more#openstack-swift) | Keystone address, project, container | Not yet |
| [Seafile](./more#seafile) | Address, library, password | Not yet |
| [Koofr](./more#koofr) | Email address, app password | Not yet |
| [pCloud](./more#pcloud) | Email address, password | Not yet |
| [OneDrive, SharePoint, Google Drive, Dropbox](./cloud-accounts) | Your account | Not yet |
| [Folder of this computer](./local) | The path | Yes, on Mac and Linux |
| [Encrypted folders](./encrypted) | A password. Works over all of the above | Yes, in the formats of Cryptomator and rclone |

“Tried with” means that [the same tests](/develop/providers#the-tests) run against this server with every change. **“Not yet” means that it is built, but nobody has used it with a real account.** Begin there with a folder that you could lose, and [say how it went](https://github.com/eliasthecactus/mountli/issues).

## Services the form knows by name

| Language | Services |
|---|---|
| WebDAV | Nextcloud, ownCloud, kDrive of Infomaniak, HiDrive, MagentaCLOUD, GMX MediaCenter, WEB.DE, Fastmail |
| SFTP | Hetzner Storage Box |
| S3 | Amazon, Backblaze B2, Cloudflare R2, Wasabi, Hetzner, Exoscale, Infomaniak, DigitalOcean Spaces, Scaleway, OVHcloud, Akamai (Linode), Storj, and every other server |

If yours is missing, choose its language and enter the address.

## What protects a newer file

The dangerous moment is when Mountli replaces a file that somebody else has just changed. How well this is prevented depends on what the storage offers:

| Storage | Protection |
|---|---|
| Nextcloud, ownCloud, S3, Azure, Google Cloud Storage, OneDrive, SharePoint, Dropbox | **By the server.** It refuses to replace the file if it has changed. |
| Other WebDAV servers, SFTP, FTP, network shares, folders of this computer | **By a look right before.** The new version is complete next to the old one by then, and takes its place in one step. A tiny gap remains. |
| Google Drive | **By a look right before.** With big files, Mountli looks again before the last piece. Google keeps the older version for 30 days. |
| Swift, Seafile, Koofr, pCloud | **By a look right before.** Most of these services keep the older version in their trash or history. |

## How a folder is deleted

Some servers delete a folder with everything in it, also what somebody else has put there a second ago. So Mountli moves a folder to a hidden name first, looks at it once more, and only then deletes it. If something new is in there, the folder comes back.

If the device disappears in the middle of this, it finishes the work when it is back. After an hour, other devices show the folder again, with a name that starts with `.mountli-away-`. What is in there was meant to be deleted, so look into it and decide.

## Secrets

Passwords and keys go into [the vault](/security#your-logins) of your device. The form shows later that there is one, never which.
