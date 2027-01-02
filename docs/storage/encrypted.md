# Encrypted folders

<Status is="partly">

Vaults of Cryptomator and folders of rclone crypt can be opened, changed and created. On the iPhone, this works in the simulator, and nobody has tried it on a real one yet.

</Status>

An encrypted folder is a layer over any other storage. The server gets files it cannot read, with names it cannot read either. On your device, everything looks as usual.

There are two formats, and both belong to other programs that are open to everybody. This page is about the one of Cryptomator, and [the last part](#the-format-of-rclone) about the one of rclone. For a new folder, take Cryptomator, unless you want to use it with rclone: it hides more, and it knows by itself whether a password is right.

## Made for Cryptomator

Mountli uses the format of [Cryptomator](https://cryptomator.org), version 8. This has two advantages:

- Vaults you already have keep working, and you can use both programs with the same vault.
- You are not tied to Mountli. If it disappears one day, Cryptomator still opens your files.

On every change to Mountli, the official library of Cryptomator creates a vault that Mountli reads and changes, reads one that Mountli has created, and looks for damage in both.

## Open a vault

1. Add a location as always, and choose the folder that contains the file `vault.cryptomator`.
2. Type the password of the vault into **Password of the encrypted folder**.

Mountli keeps the password with your other logins, encrypted on your device. The server never gets it. On the iPhone, the part for the Files app does not get it either, only the key that the app makes of it: making that needs more memory than iOS gives to this part.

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

Folders that [rclone crypt](https://rclone.org/crypt/) has encrypted can be opened as well, and both programs can work in the same one.

On every change to Mountli, the real rclone fills folders that Mountli reads and changes, and reads and compares everything that Mountli has written. This happens with each of the settings below. The storage under it is an imitation in these tests.

### Open a folder of rclone

1. Add a location as always, and choose the folder that is called `remote` in rclone.
2. Type the password into **Password of the encrypted folder**.
3. Choose **rclone crypt** under **Encrypted with**. More questions appear: the second password, if there is one, and how the names are encrypted.

If you have the file `rclone.conf`, Mountli [fills all of this in](/guide/switch#rclone).

rclone writes none of these settings into the folder, so they have to be the same in both programs:

| In rclone | In Mountli |
|---|---|
| `password` and `password2` | Yes. `password2` is also called salt |
| `filename_encryption` | `standard`, `obfuscate` and `off`. Obfuscated names are only hidden from a quick look, so choose `standard` for a new folder |
| `directory_name_encryption` | On and off |
| `filename_encoding` | `base32` and `base64`, but not `base32768`. Only for `standard` |
| `suffix` | Yes, if the names are not encrypted |
| `no_data_encryption` | No. Mountli opens only folders whose content is encrypted |

### Is the password right?

Nothing in the folder says so. Mountli finds out by opening what is there: the names, or the start of a file. If there is something and nothing of it can be opened, the password or a setting is wrong. Mountli says that, and neither shows an empty folder nor writes anything.

In an empty folder, nobody can tell. Mountli then asks you for the passwords once more, and uses them from now on. That is also how you start a new one: choose an empty folder, or one that does not exist yet.

If you change a password later, type both. Without a second one, Mountli takes it that there is none.

### What is different

- **The server sees more.** Which folder is inside which is not hidden. The same name is encrypted in the same way everywhere, so the server sees that two things are called the same. A time at the end of a file name, such as `-v2026-01-31-120000-000`, stays readable, because rclone leaves it so.
- **A weak password is found faster** than with Cryptomator. Choose a long one, and a second one as well. Without a second one, somebody can try the same guesses on all such folders at once. Mountli does not check how long it is.
- **Names have less room.** With `base32`, 143 letters fit, and fewer with accents or emoji. Mountli refuses a new name that is longer. With `base64` it is 175, but only use it on a storage that tells capital and small letters apart. OneDrive and network shares do not.
- **Names are taken as they are**, with capital letters and accents. `Letter.txt` and `letter.txt` can be two files.
- **What cannot be read** is not shown: names of another password, and files that are not encrypted. Mountli does not touch them, and a folder that contains one of them comes back when you delete it.
- **Damage** is noticed in the same way and with the same limits, in pieces of 64 KB.
- **The command line:** [`mountli add`](/guide/command-line#mountli-add) takes `vault=rclone`, with the same `--vault open` and `--vault create`.
