# Keep it safe

<Status is="partly">

The rules for a server on your own computer are in place and tested. Password, HTTPS and sessions come with release 0.3.

</Status>

Whoever gets into the web client sees your files. So it starts closed, and you open it step by step.

## The best advice first

**Do not put it on the internet if you do not have to.** A VPN such as WireGuard or Tailscale gives you the same access from outside, and nobody else can even see that something is there.

## What works today

| Rule | Why |
|---|---|
| It listens on `127.0.0.1` only | No other device can reach it |
| The address contains a secret of 256 bits, new at every start | Other programs and users of the computer do not get in by knowing the port |
| The secret is after the `#`, and the page removes it at once | It appears in no log and is not sent to other pages |
| Then a cookie holds the session, closed to scripts and to other pages | Even a mistake in the interface cannot give it away |
| Requests from other pages, and to other names, are refused | A page you visit cannot talk to Mountli behind your back |
| The page may load nothing from elsewhere and cannot be framed | There is no way out for data, and no false frame around it |

The address with the secret is printed in your terminal, because you need it to open the page. It works until Mountli is stopped. If you send the output of `mountli serve` to a file, that file contains the secret too.

## What comes with 0.3

- **A password** of at least 12 characters, stored only as a slow hash (Argon2id). Every wrong attempt makes the next one slower.
- **No start without protection.** On an address that others can reach, Mountli needs a password and HTTPS.
- **Sessions you can see:** which device, since when, and a button to end one or all.
- **Only what you choose:** you decide which locations the web client shows, and which are read only.
- **Files are never part of the page.** A web page or an SVG picture from your storage could contain a script. It is shown as text or offered as a download, from an address that has no session.

## Where the key is

On a computer, the key to your logins is in the safe of the system. A server without a desktop has none. There, you give Mountli the key as a file that only its user can read, or as a secret of your container system. Keep it apart from the backup of the data folder. Together, they open everything.

## Report a problem

Found a hole? Please [report it privately](/security#report-a-problem).
