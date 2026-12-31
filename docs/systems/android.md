# Android

<Status is="planned" in="0.2" />

Your locations appear in the file picker of the system, wherever an app lets you open or save a document, and in the **Files** app.

## How it works

Mountli is a [documents provider](https://developer.android.com/guide/topics/providers/create-document-provider), the way in that Android offers for storage. Open the menu of the file picker, and your locations are listed next to **Downloads**.

- Large files are read [piece by piece](https://developer.android.com/reference/android/os/storage/StorageManager), so a video can start before all of it has arrived.
- Uploads run as a system job. They continue when you leave the app and wait for Wi-Fi, if you want.

## What to know

- Some apps, mostly older ones, insist on a path such as `/sdcard/…`. They cannot see your locations. Android offers no other way without root.
- Mountli contains nothing from Google Play Services. It works on devices without Google, too.
