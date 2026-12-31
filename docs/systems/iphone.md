# iPhone and iPad

<Status is="planned" in="0.2">

The app itself already starts on an iPhone. Your files in the Files app follow.

</Status>

Your locations appear in Apple’s **Files** app under **Browse**, and in every app that lets you pick or save a file.

<div class="phones">

![The list of locations on an iPhone](/screens/iphone-list.webp)
![One location on an iPhone](/screens/iphone-location.webp)

</div>

## The first time

1. Add your location in Mountli.
2. Open **Files**, choose **Browse**, then the three dots and **Edit**.
3. Switch your location on.

Apple does not allow an app to do steps 2 and 3 for you. Newer versions of iOS ask on their own when you open the location.

## What to know

- **Big files** are fetched completely before they open, also films. iOS offers no way to start in the middle in the Files app.
- **Big uploads** continue in the background when the storage accepts a file in pieces. Otherwise they start again after an interruption.
- **Changes from elsewhere** appear when you open the folder. In the background, iOS decides when Mountli may look.
- **Mobile data:** you choose for each location whether it may be used. Otherwise your changes wait for Wi-Fi.

## Why the memory matters

iOS gives the part that serves your files very little memory, about 20 MB according to [reports in Apple’s developer forum](https://developer.apple.com/forums/thread/804378). Mountli therefore passes every file on in small pieces and never holds a whole one. This limit is also the reason why [rclone is not inside Mountli](/project/decisions#own-providers-instead-of-rclone).
