# Earlier versions

<Status is="works" />

Some servers keep a file as it was before every change. Mountli shows these versions and brings one back.

1. Open the location and choose **Files**.
2. Press the clock next to a file. Mountli asks the server and lists what it has, with the time and the size.
3. Press **Restore** next to the version that you want.

The old content becomes the newest version of the file, on all your devices. The one from before joins the list, so you can change your mind.

## Where it works

| | |
|---|---|
| Nextcloud | Without any setting. The server thins out old versions after a while, and keeps fewer when space runs out. |
| S3 | If versions are switched on for the bucket. With a key of your own rights, it also needs [two more permissions](/storage/s3#earlier-versions). |
| Google Cloud Storage | If versions are switched on for the bucket |
| OneDrive | Without any setting, for 30 days. With an account from work or school, somebody there may have switched it off. |
| Google Drive | Without any setting. Google keeps a version for 30 days, or for less time if there are 100 newer ones. |
| Dropbox | Without any setting. Dropbox keeps them for 30 days with Basic, Plus and Family, and for 180 or 365 days with the bigger plans. |
| WebDAV, SFTP, FTP, network shares | No. These servers only have the newest version. |

With OneDrive, Google Drive and Dropbox, this has only been tried against imitations of these services, like [everything else there](/storage/cloud-accounts). Nobody has used it with a real account yet.

An [encrypted folder](/storage/encrypted) on one of these servers has them as well. The server keeps the encrypted files, and your device opens them.

## Good to know

- Mountli restores nothing while your own changes of this file are still on their way, or while somebody else has just changed it. It says so, and you try again a moment later.
- A restored file gets the time of today, so that programs for backups notice it.
- In a location that is **read only** there is no clock, because nothing may change there.
