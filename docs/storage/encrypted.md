# Encrypted folders

<Status is="partly">

Vaults of Cryptomator can be opened, changed and created. The format of rclone comes later. On the iPhone, nobody has tried it yet.

</Status>

An encrypted folder is a layer over any other storage. The server gets files it cannot read, with names it cannot read either. On your device, everything looks as usual.

## Made for Cryptomator

Mountli uses the format of [Cryptomator](https://cryptomator.org), version 8. This has two advantages:

- Vaults you already have keep working, and you can use both programs with the same vault.
- You are not tied to Mountli. If it disappears one day, Cryptomator still opens your files.

On every change to Mountli, the official library of Cryptomator creates a vault that Mountli reads and changes, reads one that Mountli has created, and looks for damage in both.

## Open a vault

1. Add a location as always, and choose the folder that contains the file `vault.cryptomator`.
2. Type the password of the vault into **Password of the encrypted folder**.

Mountli keeps the password with your other logins, encrypted on your device. The server never gets it.

## Create a vault

1. Choose an empty folder, or one that does not exist yet.
2. Type a new password with at least 8 characters into **Password of the encrypted folder**.
3. Mountli sees that the folder is empty and asks for the password once more.

Mountli never turns a folder with files into an encrypted one. Create an empty one and move your files into it.

## What the server still sees

- How many files and folders there are, and how big each file is
- When something changes, and which encrypted file it is
- How many things are in each folder. The names of the folders and which one is inside which are hidden, but whoever watches for a long time can guess some of it.
- That this is a vault of Cryptomator

It can also delete files, give back an older version of one, or cut off the end of a file between two of the pieces that are described below. The format has no way to notice that. An encrypted folder keeps your files secret. It does not replace a backup.

## If you lose the password

Then the files are lost. Nobody can bring them back, neither the provider nor the people who write Mountli. Write the password down and keep it in a safe place. Keep a copy of the file `masterkey.cryptomator` as well: without it, the password alone opens nothing.

## Damage is noticed

A file is encrypted in pieces of 32 KB, and each piece carries its own proof. If something in a piece was changed, Mountli says that the content is damaged and never shows wrong content. A folder whose content is missing is an error as well, and never looks like an empty one.

## What to know

- **Other kinds of vaults** cannot be opened: those of Cryptomator Hub, and vaults in a format older than 8. Cryptomator upgrades the old ones when you open them there.
- **Links** in a vault are not shown, and neither is anything with a name that cannot be read, such as a copy that a sync program made because of a conflict. Mountli does not touch them. A folder that contains one of them comes back when you delete it.
- **The trash** of the server is not shown for an encrypted folder. The server only knows names that say nothing, and Mountli cannot tell what they were.
- **Space for uploads:** a file is encrypted on your device before it is sent. Until then, a big file needs its size a second time on your disk.
- **Accents** are always written in the short form, as Cryptomator does it.
- **Speed:** each folder and each change needs a few more questions to the server than without encryption. You notice it with many small files.
- **Two devices at the same time:** if somebody puts a file into a folder that you are just deleting, the folder comes back with everything in it that was not deleted yet. If its name is taken by then, it gets a number.
- **Interruptions:** if Mountli is stopped in the middle of a deletion, encrypted content can stay behind that nobody sees any more. It only takes space. The health check of Cryptomator finds it.
- **Once encrypted, always encrypted:** a location remembers that it is a vault. If the password gets lost on this device, Mountli asks for it and never shows the encrypted names as if they were your files.
- **The command line:** [`mountli add`](/guide/command-line#mountli-add) opens an encrypted folder with `--vault open` and makes a new one with `--vault create`.

## The format of rclone

[rclone crypt](https://rclone.org/crypt/) is planned for later. Folders that are encrypted with it cannot be opened yet.
