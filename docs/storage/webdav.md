# Nextcloud and WebDAV

<Status is="planned" in="0.1" />

Works with Nextcloud, ownCloud, and every other server that speaks WebDAV.

## Nextcloud

1. In Nextcloud, open **Settings**, then **Security**, and create an **app password** named Mountli. It can be withdrawn later without changing your real password.
2. In Mountli, choose **Nextcloud, WebDAV** and enter the address you also use in the browser, such as `https://cloud.example.ch`.
3. Enter your user name and the app password.

Mountli finds the right path by itself. If your account has two-factor login, the app password is the only one that works.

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
