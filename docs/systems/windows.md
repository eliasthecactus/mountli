# Windows

<Status is="partly">

Folders you can write to work. They are tested with every change, also with random work on both sides and with crashes, but on a Windows without a person in front of it. This part is younger than the others, so do not trust it with files that exist nowhere else yet. There is no installer, so you [build Mountli yourself](/guide/try-it).

</Status>

Your locations appear in the sidebar of Explorer, with the status signs you know from OneDrive.

## How it works

Mountli uses the [Cloud Files API](https://learn.microsoft.com/windows/win32/cfapi/build-a-cloud-file-sync-engine) of Windows 10 and 11, the same one as OneDrive. It is part of Windows, so there is no driver and no question for an administrator.

- **Files are fetched** when a program opens them. Windows shows the progress.
- **Free up space** in the menu of a file removes the local copy.
- **Always keep on this device** keeps it. For a folder, this includes everything in it.
- **What you save** goes to the server as soon as the program has closed the file. Without a network, it waits on your computer.

Mountli has to run for this. It sits in the tray, also when its window is closed, and can start when you log in.

## What to know

- Each location is a folder in `Mountli` in your home folder, not a drive letter. If an old program insists on a letter, `subst M: "%USERPROFILE%\Mountli\Nextcloud"` gives it one.
- **Big files** are fetched completely before they open, also films. [This is the price](/develop/systems#windows-cloud-files) for copying with every program.
- **When Mountli is not running,** you can work with everything that is already on your computer. Mountli brings it over at the next start.
- **What others change** on the server [shows up by itself](/guide/changes), after a few seconds or up to 40, depending on the server.
- **Names** that Windows does not allow stay on the server and are not shown. If two names differ only in capital letters, you see one of them.
- **In a location that is read only,** programs get the error “Access is denied” or “Access to the cloud file is denied”.
- If you **remove a location**, its folder goes as well. Only files that the server does not have yet stay there.
- The folder must be on a disk with NTFS, which is the case on nearly every computer.
- Without a certificate from Microsoft, SmartScreen warns at the first installation. Click **More info**, then **Run anyway**, after you have [compared the checksum](/develop/releasing#check-a-download).
