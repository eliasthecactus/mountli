# What Mountli is

Mountli shows files that live somewhere else, on your NAS, your Nextcloud, a server or in a cloud, as an ordinary folder on your device. You open, edit and save them in the programs you already use.

<Status is="partly">

The app, its interface and the web server exist. Showing real storage as a folder is what gets built next. The [roadmap](/project/roadmap) says when.

</Status>

## What makes it different

- **Files come when you need them.** The folder shows everything, but a file is only fetched when you open it. A folder with a terabyte takes almost no room.
- **A save is finished when the server has confirmed it.** Until then, your change waits in an outbox on your device. It survives a crash, a restart and a week without network. [How a save works](/develop/saving)
- **You always see where a file is.** [Two dots](./two-dots) show it: one for your device, one for the server.
- **It uses the way in that each system offers.** The same one as iCloud Drive on a Mac, or OneDrive on Windows. There is no driver to install.
- **There is nobody in between.** Your device talks directly to your storage. Mountli has no account, no server of its own and no statistics about you.

## What it is not

- **Not a backup.** When you delete a file, it is deleted on the server too. Keep a backup of your storage.
- **Not a tool that keeps two folders equal**, such as Syncthing. There is one place where your files live, and your devices look into it.
- **Not another cloud.** Mountli brings no storage of its own.

## Where to go from here

- [Try it today](./try-it), with made-up locations
- [What each system can do](/systems/)
- [Which storage works](/storage/)
