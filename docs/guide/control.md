# More control

<Status is="works" />

Nothing here has to be set. Each of these is for somebody who needs exactly that.

## Names that are never uploaded

A folder such as `node_modules` has thousands of files that nobody needs on the server. Write such names into **Never upload** when you add or change a location, one on each line:

```
node_modules
*.iso
~backup-??
```

A `*` stands for any text and a `?` for one sign. Capital letters make no difference. The names count for files and for folders, wherever they are in the location. A folder stays here with everything in it.

- **Only for what is new.** What is on the server already goes on as before, so a new pattern never deletes anything there.
- **With another name it goes on its way.** The same happens to everything that waited when you take a pattern away.
- **It exists once.** Nobody has a second copy of these files.
- If somebody else deletes a folder on the server while such a file is still in yours, the folder comes back, because your file needs a place.

Some names never go to a server, without any setting: what Finder, Explorer, Office and other programs write only for themselves, such as `.DS_Store`, `Thumbs.db` and `~$Letter.docx`.

## Everything on this device

Usually, a file comes when you open it. With **Keep everything on this device**, Mountli also fetches everything else, and what others add later. The device then has a second copy of the whole location.

This is a copy and no archive: a file that somebody deletes on the server disappears here as well. [Earlier versions](./versions) help with changes.

It works on Mac, Windows, Linux and Android. On an iPhone, Apple does not allow it. For a single folder, use **Keep on this device** in the list of files.

## A limit for the speed, and when

Under **Settings**, all locations together get a limit for uploads and one for downloads. With **Only at certain times**, the limits count from one time to another, for example during working hours, and only from Monday to Friday if you like. From 22:00 until 6:00 is one night. At all other times there is no limit.

Mountli goes by the clock of the device and follows within half a minute. On an iPhone, there is no limit.

## Another computer

**Settings**, **Another computer** writes all your locations into one file. The other Mountli reads it under **Add a location**, **Choose files**. What is there already is not added twice.

- **With the logins**, they are encrypted with a password that you choose. Whoever has the file and the password has your logins, so send them in two different ways, and delete the file afterwards.
- **Without them**, the other computer asks for each password.
- A browser never gives the logins out. Use the app, or [`mountli export`](./command-line#export).

Nobody can put another server into a file with logins without its password, because Mountli checks that as well. [How it is encrypted](/security#a-file-for-another-computer)
