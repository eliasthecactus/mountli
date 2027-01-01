# Nextcloud and WebDAV

<Status is="planned" in="0.1" />

Works with Nextcloud, ownCloud, and every other server that speaks WebDAV.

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

Enter the full address of the WebDAV folder. Mountli tries whether files can be read, written and protected, and shows the result.

## What Mountli uses

| | Nextcloud, ownCloud | Others |
|---|---|---|
| Replace only if unchanged | Yes, `If-Match` | If the server supports it |
| Big files in pieces | Yes | No, an interrupted transfer starts again |
| Checksum after a transfer | Yes | Size only |
| Fast look for changes | Yes, folders carry a mark that changes with their content | Every open folder is listed |

## Certificates

An address with `http://` is only accepted inside your own network, after a warning. If your server uses a certificate of its own, Mountli shows its fingerprint once and remembers it. A changed certificate is never accepted in silence.
