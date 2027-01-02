# Who has a document open

<Status is="works" />

If two people change the same document at the same time, somebody has to compare two versions afterwards. Some servers can prevent that: whoever opens a document locks it for everybody else until it is closed.

Mountli does this by itself for Word, Excel, PowerPoint and LibreOffice:

- **You open a document:** Mountli locks it on the server. Others see your user name next to it, and can only read it. When you close it and the server has your last version, the lock goes away.
- **Somebody else has it open:** it can only be read here until they close it, and the list of files says who it is. Word and the others show such a document as read only.
- **You were second by a moment:** Mountli tells you, in the window and with a notice of the system. Nothing is lost either way. If both of you save it, [both versions stay](./conflicts).
- **You save while it is locked:** the change waits on your device, with the name of the person next to it, and goes to the server as soon as the document is free.

## Where it works

| | |
|---|---|
| WebDAV | If the server knows locks, which means "class 2". Apache does if `DavLockDB` is set, and so do many others. |
| Nextcloud | From version 34 on without doing anything. Before, with the app [Temporary files lock](https://apps.nextcloud.com/apps/files_lock) on the server. Mountli also shows what somebody has locked on the page of the Nextcloud. |
| Network shares (SMB) | Not by Mountli itself. If a Windows computer has a document open there, your change waits until it is closed. |
| Everything else | No. These services know no locks, or none that other programs can use. |
| [Encrypted folders](/storage/encrypted) | Not yet |

On the Mac, Linux and Android, a locked file is read only. On Windows, Mountli tells you, and Word opens the document as usual.

## Good to know

- **How Mountli notices it.** No system says which program has a file open. Office and LibreOffice write a small file next to an open document, for example `~$Letter.docx`, and Mountli goes by that. It never reaches the server. Programs without such a file, for example for photos or text, lock nothing.
- **If a device disappears** with a document open, its lock ends by itself after five minutes.
- **Word hides the first two letters** of a longer name in its small file. If two documents in a folder only differ there, such as `01 Offer.docx` and `02 Offer.docx`, Mountli does not guess and locks none.
- **A lock is a courtesy** and not what keeps your files safe. Mountli compares before every save, with or without locks.

