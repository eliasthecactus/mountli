# From another program

<Status is="works" />

Mountli takes over what Mountain Duck, Cyberduck or rclone know about your servers, so that you do not have to type it again.

1. Choose **Add a location**, and go down to **From another program**.
2. Press **Choose files**, and choose one or more files.
3. Mountli lists what it has found. Choose one, add what is missing, and press **Connect**.

Mountli reads the files on your device. It sends them nowhere, and changes nothing in the other program. You can use both next to each other.

## Mountain Duck and Cyberduck

Each bookmark is a file that ends with `.duck`. Drag a bookmark out of the window of Cyberduck into a folder to get it.

Passwords are not in these files, because both programs keep them in the keychain. Mountli does not ask for them there, so you type each one once.

## rclone

This command says where the file is:

```bash
rclone config file
```

Passwords come along. rclone writes them in a way that is not readable at first sight, and the key for it is [public](https://github.com/rclone/rclone/blob/master/fs/config/obscure/obscure.go). If you have protected the whole file with a password, take it away with `rclone config` first.

## What does not come along

| | |
|---|---|
| Private keys for SFTP | Only the place of the file is known. Mountli says where it is, and you paste its content. |
| The bucket, from rclone | rclone writes it into every command and not into the file. |
| Logins for Dropbox, Google Drive and OneDrive | They belong to the other program. You sign in again with the browser. |
| Box, Backblaze without S3, and others | Mountli does not know them yet. It names every entry that it leaves out. |
| Some encrypted folders of rclone crypt | Those with obfuscated names, and a few [other settings](/storage/encrypted#the-format-of-rclone). All others come along, with their passwords. |
| Settings for speed and local copies | Mountli has its own |
