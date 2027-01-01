# Nextcloud and WebDAV

<Status is="works" />

Works with Nextcloud, ownCloud, and every other server that speaks WebDAV. The tests run against Nextcloud and Apache.

## Nextcloud

1. In Mountli, choose **Nextcloud** and enter the address you also use in the browser, such as `https://cloud.example.ch`.
2. Press **Sign in with the browser**. The page of your own Nextcloud opens.
3. Sign in there as always, also with a second factor, and press **Grant access**.

Mountli continues by itself. You never type your password into Mountli: your Nextcloud makes an app password that is only for Mountli. You find it in **Settings**, then **Security**, under the name Mountli, and can withdraw it there at any time. This works on every device, also in the web client.

Mountli only opens a page that belongs to the server you have typed. If your Nextcloud believes that it has another address, Mountli says so and stops. Then `overwritehost` in the configuration of the Nextcloud is wrong.

### With an app password

Choose **Use an app password instead** if the login in the browser does not work, for example because the server does not offer it.

1. In Nextcloud, open **Settings**, then **Security**, and create an **app password** named Mountli.
2. Enter your user name and the app password in Mountli.

If your account has two-factor login, the app password is the only one that works.

## ownCloud

ownCloud does not offer the login in the browser that Nextcloud has. Create an app password there, in **Settings**, then **Security**, and enter it in Mountli.

Mountli finds the right path by itself, for both.

## Other servers

Choose **WebDAV** and enter the full address of the folder. Mountli tries the login before it stores the location.

## What Mountli uses

| | Nextcloud, ownCloud | Others |
|---|---|---|
| Replace only if unchanged | Yes, `If-Match` | A look right before |
| How a file is replaced | By the server itself, which never shows half a file | Written under a hidden name that starts with `.mountli-`, then moved into place |
| [Trash](/guide/trash) | Nextcloud: yes, with the app **Deleted files** | No |
| Time of the change | Kept, `X-OC-Mtime` | If the server supports it |
| Moving and renaming | One step, and it stays the same file with its history and shares | One step |
| Free space | Shown if the account has a limit | If the server says it |

A big file goes to the server as one request. If the connection breaks, it starts again from the beginning. Sending in pieces that continue comes later.

## Certificates

An address with `http://` works, but everybody on the way can read your password. Use it only inside your own network.

Mountli trusts the certificates your system trusts. If your server uses one of its own, add its authority to the system: Keychain Access on a Mac, the certificate manager on Windows, `update-ca-certificates` on Linux. On Android, added certificates do not count yet.

## On the command line

```bash
mountli add Cloud webdav address=https://cloud.example.ch/remote.php/dav/files/anna user=anna
```
