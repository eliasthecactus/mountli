# When something does not work

<Status is="partly">

This page grows with Mountli. It covers what can go wrong today.

</Status>

## “Mountli is already running with this data”

Two processes must never write the same database, so the second one stops. Close the app, or stop `mountli serve` with Ctrl+C. After a crash there is nothing to clean up: the system releases the lock by itself.

## “This data was written by a newer version”

You opened the data with an older Mountli than before. It refuses, because it could damage what it does not understand. Install the newer version again.

## “This page needs its full address”

The address that `mountli serve` prints ends with a `#` and a long secret. Open the complete address. If you closed the terminal, start `mountli serve` again for a new one.

## “Mountli cannot listen on port 8717”

Another program uses the port. Choose any free one:

```bash
mountli serve --port 0
```

## The folder is there, but nothing in it opens

Mac and iPhone ask you first, and until then they do not start Mountli:

- **Mac:** open **System Settings**, **General**, **Login Items & Extensions**, press the **ⓘ** next to **Mountli**, and switch **File Provider** on. The switch is only there once Mountli has a location.
- **iPhone, iPad:** open **Files**, tap **Browse**, tap the location, and choose **Turn On**.

## “Operation timed out” on a Mac

A program says this about a file when the system could not fetch it. There are two usual reasons:

- **The disk is full.** macOS has no other words for this in such a folder. A film needs as much free space as it is long.
- **The server does not answer.** Mountli then says so in its window.

## Something does not go to the server

Open the location in Mountli. It says what it is waiting for:

| Mountli says | What to do |
|---|---|
| It cannot reach the server | Nothing. Your changes are on your device, and go out by themselves later. |
| The server does not accept the login | Enter the password again. Many services want a password for apps. |
| The server shows another key | For SFTP. Ask whoever runs the server whether the key has changed. If not, somebody may be in between. |
| The server refuses a file | The reason is next to it, for example a full storage or a name that is not allowed there. |
| Many deletions wait | Look at the number. Agree if it was you. |

## “The stored login belongs to the old address”

You changed the address or the user of a location. Mountli does not send the stored password to a new place, so enter it again.

## “Changes are not on the server yet”

You want to remove a location, or to give it another folder or bucket, while something is still on its way. Files, new names, new folders and deletions all count. Wait until the location says that everything is saved, and try again.

With another folder, a location starts from the beginning: Mountli forgets the local copies of the old one and what you had marked with **Keep on this device**. Your files on the server stay as they are.

## Something is named “.mountli-away-…”

While two files swap their names, and before a folder is deleted, Mountli gives one of them such a name for a moment. If the device is switched off right then and does not come back, the name stays, and after an hour everybody sees it. The content is complete. Look into it, give it a good name, or delete it.

Names that only start with `.mountli-` are unfinished uploads. Mountli removes them after two days.

## The window stays empty on Linux

Some graphics drivers have trouble with the web view of the system. Start Mountli once like this:

```bash
WEBKIT_DISABLE_DMABUF_RENDERER=1 mountli-app
```

If this helps, please [tell us](https://github.com/eliasthecactus/mountli/issues) which graphics card and distribution you use.

## Report a problem

[Open an issue](https://github.com/eliasthecactus/mountli/issues) with the version, your system, and what you did. For a [security problem](/security#report-a-problem), use the private way instead.
