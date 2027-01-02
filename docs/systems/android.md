# Android

<Status is="planned" in="0.2">

It already works in the app that you [build yourself](/develop/start#on-android).

</Status>

Your locations appear in the file picker of the system, wherever an app lets you open or save a document, and in the **Files** app. You can read and write there, unless a location is read only.

## How it works

Mountli is a [documents provider](https://developer.android.com/guide/topics/providers/create-document-provider), the way in that Android offers for storage. Open the menu of the file picker, and your locations are listed next to **Downloads**.

- Large files are read [piece by piece](https://developer.android.com/reference/android/os/storage/StorageManager), so a video can start before all of it has arrived. An app can also change a part of a file.
- What an app saves is on your device first, and you can go on without a network. A system job brings it to the server, also when you leave the app, when Android ends it, and after a restart of the device. It waits for a network, which can be Wi-Fi or mobile data. With [Save mobile data](/guide/control#saving-mobile-data), it waits for Wi-Fi.
- A file stays the same one when you rename or move it. An app that has opened it before finds it again.

## Photos of the phone

A location can get every photo and video that the camera makes. Switch it on when you add the location, or later under **Change**: **Bring the photos and videos of this phone here**. Android then asks whether Mountli may see them. Nobody is asked before.

- **What goes there:** everything in the camera's folder (`DCIM`), also what was there before. Screenshots and pictures from other apps stay on the phone, unless your phone keeps them in that folder.
- **Where:** in the folder that you choose, with one for each month, such as `/Photos/2027/01/IMG_0815.jpg`. The newest ones go first.
- **When:** usually less than a minute after the photo, and otherwise within an hour. With [Save mobile data](/guide/control#saving-mobile-data), photos wait for Wi-Fi. You do not have to open Mountli for that. The first time can take long, because Android gives an app only some minutes at a time.
- **Nothing is ever deleted**, neither on the server nor on the phone. If you delete a photo on one side, it stays on the other, and Mountli does not bring it a second time.
- **As the camera made them:** with the place where they were taken, and videos in their own format.
- A photo that has the same name and size on the server already counts as the same one. So nothing is doubled after a new installation. If only the name is the same, the new one gets a number.
- A photo that you edit on the phone is a new one, and both are kept.

This is a way to your server, and no backup that checks itself. Have a look from time to time whether the newest photo is there.

## What to know

- Some apps, mostly older ones, insist on a path such as `/sdcard/…`. They cannot see your locations. Android offers no other way without root.
- A file that an app creates gets a number if its name is taken, for example `Letter (1).txt`.
- An app can write a file anew, change a part of it or add something at its end. It cannot make an open file shorter, because Android has no way for that here.
- Within a location, moving is one step on the server. Between two locations, the **Files** app copies and then deletes.
- Search finds files and folders by their name, in the location that you have open. It shows up to 50 results, and it only knows what your device has seen before. What is in a folder that you have never opened is missing.
- The files that you have opened last appear under **Recent** on Android 8 and 9. Newer versions show only files there that are on the device itself.
- The app needs the WebView of Android from 2023 or newer, which the app store keeps up to date. With a much older one, its window stays empty. Your locations still work in other apps.
- Mountli trusts the certificates of Android. A certificate that you have added yourself does not count.
- Mountli contains nothing from Google Play Services. It works on devices without Google, too.
