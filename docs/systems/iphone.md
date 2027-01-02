# iPhone and iPad

<Status is="partly">

Works in the simulator with iOS 18 and iOS 26, in the app that you [build yourself](/develop/start#on-an-iphone). Nobody has used it on a real iPhone yet.

</Status>

Your locations appear in Apple’s **Files** app under **Browse**, and in every app that lets you pick or save a file.

<div class="phones">

![The list of locations on an iPhone](/screens/iphone-list.webp)
![One location on an iPhone](/screens/iphone-location.webp)

</div>

## The first time

1. Add your location in Mountli.
2. Open **Files** and choose **Browse**, then **Mountli**.
3. iOS asks whether you want to turn it on. Choose **Turn On**.

Apple does not allow an app to do this for you. Until then, Mountli reminds you.

## What you can do there

Open, save, rename, move and delete files, create folders, and bring in whole folders. A change goes to the server right away, also when Mountli is not open.

Without a network, your changes are safe on the iPhone and wait. They go to the server the next time you open **Files** or Mountli, or when iOS wakes Mountli up in the background.

## In the background

Only iOS decides when an app may work while nobody uses it. Mountli asks for it in two ways: for half a minute from time to time, and for longer when nobody needs the iPhone, mostly at night while it charges. Then it sends what is left in all locations.

- iOS looks at how you use your iPhone. If you hardly ever open Mountli, it may not come for days. An app that you swipe away in the app switcher is not woken up at all until you open it again.
- **Settings**, **General**, **Background App Refresh** has to be on for Mountli. In Low Power Mode, it is off for all apps.
- Whether something is still waiting is always in Mountli, next to the location.

There is no such thing in the simulator, so nobody has seen this on a real iPhone yet. If it matters that a file has arrived, open Mountli and look.

## What to know

- **Big files** are fetched completely before they open, also films. iOS offers no way to start in the middle in the Files app.
- **Local copies** belong to iOS. It removes those that you have not used for a long time when space gets short. **Keep on this device** is not possible, because Apple offers it on the Mac only. **Remove Download** in the menu of a file frees its space at once.
- **Pausing** a location is not possible either. iOS can only show a folder or take it away.
- **Changes from elsewhere** appear when you open the folder. In the background, iOS decides when Mountli may look.
- **Your home network:** if the server is at home, iOS asks once whether Mountli may reach devices in your network. Without this, nothing can be found there.

## Why the memory matters

iOS gives the part that serves your files very little memory, about 20 MB according to [reports in Apple’s developer forum](https://developer.apple.com/forums/thread/804378). Mountli therefore passes every file on in small pieces and never holds a whole one. This limit is also the reason why [rclone is not inside Mountli](/project/decisions#own-providers-instead-of-rclone).
