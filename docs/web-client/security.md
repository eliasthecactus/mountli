# Keep it safe

<Status is="works" />

Whoever gets into the web client sees your files. So it starts closed, and you open it step by step.

## The best advice first

**Do not put it on the internet if you do not have to.** A VPN such as WireGuard or Tailscale gives you the same access from outside, and nobody else can even see that something is there.

## The door

| Rule | Why |
|---|---|
| Without `--address`, it accepts only the computer it runs on | No other device can reach it by accident |
| With it, Mountli needs a password and HTTPS, and does not start without them | Nobody has to remember to switch protection on |
| It answers only under this one address | A page you visit cannot talk to Mountli behind your back, and a stranger's name that points to your server is of no use |
| The password has at least 12 characters, and only a slow hash of it is stored (Argon2id) | Whoever gets the file cannot read the password, and trying is expensive |
| After three wrong passwords, the next attempt from there has to wait, longer every time, up to a minute | Guessing leads nowhere |
| A new password ends all sessions | Whoever knew the old one is out |

On your own computer, a secret of 256 bits in the address takes the place of the password. It is new at every start. It comes after the `#`, which a browser never sends, and the page removes it at once. The address is printed in your terminal. If you send the output of `mountli serve` to a file, that file contains the secret too.

## Once you are in

A cookie holds the session. It is closed to scripts and to other pages, and over HTTPS it is bound to this one address. A session ends when nobody has used it for 30 days, and when Mountli is started again.

Under **Settings**, **Signed in**, you see every browser that is in. You can sign out each of them, or all others at once.

## Files are strangers {#files-are-strangers}

A file in your storage may come from somebody else. A web page, an SVG picture or a PDF can contain a script, and if a browser ran it as a part of Mountli, it could do everything that you can do.

So Mountli has a short list of kinds that it shows: pictures, films, music and text. HTML and SVG count as text, and you see their source. Everything else is a download. On top of that, each file comes with rules for the browser: it is what Mountli says it is, it may load nothing, run nothing, and knows nothing of your session.

The interface itself may load nothing from elsewhere either, and no other page can put a frame around it.

## Show less

With `--only`, the browser sees only the locations that you name. For everybody who gets in, the others do not exist. With `--read-only`, nobody changes anything, whatever they send. Both rules are kept by the server and not only by the page.

There is one password for everybody who uses the same Mountli. For somebody who may see less, start a second one with a data folder and a password of its own.

## Where the key is

On a computer, the key to your logins is in the safe of the system. A server without a desktop has none. There, you give Mountli the key as a file that only its user can read: `MOUNTLI_KEY_FILE` names it, and Mountli creates it at the first start. In the container, it is `/key/vault.key`. Keep it apart from the backup of the data folder. Together, they open everything.

## What is not there yet

- A second factor, or a login through your own identity provider. A VPN or a proxy with its own login is the way to get one today.
- An independent check by people who break into things for a living

## Report a problem

Found a hole? Please [report it privately](/security#report-a-problem).
