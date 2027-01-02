# More storage

All of these are built. Which ones have been tried with a real server is in [the comparison](./).

Azure, Google Cloud Storage and Swift have no real folders. What [S3 says about renaming a folder](./s3#what-to-know) is true for them as well.

## Azure Blob Storage

You need the name of the storage account, the container, and one of these:

- **Access key:** in the Azure portal under **Security + networking**, **Access keys**. It opens the whole account.
- **SAS token:** better, because it can be limited to one container and to a date. It needs the permissions to read, add, create, write, delete and list.

```bash
mountli add Archive azure account=mystorage container=documents
```

## Google Cloud Storage

1. In the Google Cloud console, create a **service account** for Mountli.
2. Give it the role **Storage Object User** for the bucket, and only there.
3. Create a key of the type JSON. Paste the whole content of this file into Mountli. Mountli takes only this kind of key. Google has others that make a program read files of your computer.

```bash
MOUNTLI_PASSWORD="$(cat key.json)" mountli add Media gcs bucket=my-bucket
```

This is the storage for developers. For the files of a Google account, see [Google Drive](./cloud-accounts).

## OpenStack Swift

You need the address of Keystone with its version, such as `https://identity.example.ch/v3`, the project, the container, a user and a password. The domain is `Default` if you name none.

```bash
mountli add Cluster swift address=https://identity.example.ch/v3 project=media container=films user=anna
```

Many of these services also speak [S3](./s3). If yours does, use that: it can refuse to replace a newer file, and Swift cannot.

## Seafile

You need the address you also use in the browser, your email address, your password, and the name of a library. Each library is a location of its own. Libraries that are encrypted in Seafile cannot be opened.

If your account uses two-factor login, this way in does not work. Use the WebDAV of Seafile then, if your server offers it.

```bash
mountli add Team seafile address=https://seafile.example.ch library=Documents user=anna@example.ch
```

## Koofr

In Koofr, open **Preferences**, then **Password**, and create an app password. Your usual password is not accepted.

```bash
mountli add Koofr koofr user=anna@example.ch
```

## pCloud

You need your email address, your password, and the place where your account is, Europe or the United States. You chose it when you signed up. With two-factor login, this way in does not work.

```bash
mountli add pCloud pcloud region=eu user=anna@example.ch
```

## Something else

Many devices and services speak one of the usual languages without saying so loudly:

- **Synology, QNAP, TrueNAS, Unraid:** SFTP or WebDAV can be switched on in the settings. SFTP is the better choice at home.
- **A hosting package:** nearly always SFTP or FTP
- **Proton Drive, iCloud Drive, Mega:** not possible yet. They have no open way in, or one that needs work of its own. See the [roadmap](/project/roadmap#release-0-8-more-storage).
