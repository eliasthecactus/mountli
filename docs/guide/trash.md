# Trash

<Status is="works" />

Many servers keep what was deleted for a while. Mountli shows what is in there and puts it back to where it was.

1. Open the location and choose **Files**.
2. Press **Trash**. Mountli asks the server and lists what was deleted, the newest first, with the old folder, the time and the size.
3. Press **Restore** next to what you want back.

It is in its old folder again at once, in Mountli and on all your devices.

The list contains only what was in the folder of this location. It does not matter who has deleted it, or with which program.

## Nothing is replaced, and nothing is deleted

Mountli looks at the old place right before it restores something:

| | Nextcloud | Google Drive | Dropbox |
|---|---|---|---|
| The name is taken by now | It comes back beside the other one, as `Plan (restored).txt` | Mountli says so, and it stays in the trash | Mountli says so, and it stays in the trash |
| The folder around it is gone | Mountli says so. Restore the folder first, or create a new one with its name. | The same as with Nextcloud | Mountli creates the folder again |

Mountli never empties a trash, and never deletes anything in there for good. Only the website of your storage can do that.

## Where it works

| | |
|---|---|
| Nextcloud | If the app **Deleted files** is turned on, as it is from the start. Files and folders stay there for 30 days, unless somebody has changed that, and for less time when space runs out. |
| Google Drive | Files and folders, for 30 days. Only what you may take back yourself. |
| Dropbox | Files only, for 30 days with Basic, Plus and Family, and for longer with the bigger plans. A deleted folder appears as its files. |
| OneDrive | Not in Mountli. Microsoft gives programs no list of what was deleted. Use the recycle bin on the website. |
| [Encrypted folders](/storage/encrypted) | Not in Mountli. The server only knows names that say nothing. |
| WebDAV, SFTP, FTP, network shares, S3 and the other services | Not in Mountli. Most of these servers have no trash. Some have one on their website. |

Where it does not work, there is no button. ownCloud is the exception: it has the same kind of address as Nextcloud and another kind of trash, so Mountli shows the button and then says that it finds no trash.

The trash of Nextcloud is part of the tests with a real one that run on every change. With Google Drive and Dropbox, it has only been tried against imitations of these services, like [everything else there](/storage/cloud-accounts). Nobody has used it with a real account yet.

## Good to know

- **A long trash:** Mountli shows at most 500 entries, and says so if the server has more. With Nextcloud, these are the newest. Google sorts by the last change of a file. Dropbox wants a question for every single file, so Mountli looks at 500 of them, which do not have to be the newest.
- **No time with Google Drive:** Google does not say when something in **My Drive** was deleted.
- **On the website,** a folder that Mountli has deleted has a name that starts with `.mountli-away-` and ends with its own. Mountli gives it that name so that nobody sees half a folder while it is deleted. In the list of Mountli it has its own name, and it comes back with it.
- In a location that is **read only** you see the list, and nothing can be restored.
- If the server gives an answer that Mountli does not understand, you see an error, and never an empty trash.
