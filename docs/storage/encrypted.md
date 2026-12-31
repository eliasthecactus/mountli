# Encrypted folders

<Status is="planned" in="0.4" />

An encrypted folder is a layer over any other storage. The server gets files it cannot read, with names it cannot read either.

## Compatible with rclone

Mountli uses the format of [rclone crypt](https://rclone.org/crypt/). This has two advantages:

- Folders you have already encrypted with rclone keep working.
- You are not tied to Mountli. If it disappears one day, rclone still opens your files.

## What the server still sees

- How many files there are, how big they are, and when they change
- The depth of your folders

## If you lose the password

Then the files are lost. Nobody can bring them back, neither the provider nor the people who write Mountli. Mountli shows a recovery sheet once, when you create the folder. Print it.

## Something to know about checksums

Mountli can compare the encrypted file with what the server has, but the format does not store a checksum of the original. Each piece of 64 KiB carries its own proof, so damage is noticed when a file is read.
