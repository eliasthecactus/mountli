# Run it on a server

<Status is="partly">

Everything on this page works. There is no finished download before release 0.3, so you build the container or the program yourself.

</Status>

You need three things: a machine that is always on, a name for it such as `files.example.ch`, and a password. Mountli does not start for other devices without a password and without HTTPS.

## As a container

Build the image once:

```bash
docker build -t mountli https://github.com/eliasthecactus/mountli.git
```

```yaml
# compose.yaml
services:
  mountli:
    image: mountli
    restart: unless-stopped
    user: "1000:1000"
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    environment:
      MOUNTLI_ADDRESS: https://files.example.ch
    ports: ["127.0.0.1:8717:8717"]
    volumes: ["./data:/data", "./key:/key"]
    tmpfs: ["/tmp"]
```

The container needs no special rights, because it mounts nothing. What it has to remember is in `./data`, and [the key to your logins](./security#where-the-key-is) is in `./key`. Create both folders first, so that they belong to you and not to `root`.

Set the password, and then start it:

```bash
mkdir data key
docker compose run --rm mountli password
docker compose up -d
```

The port is only open for the machine itself. The next step is a proxy that lets others in.

## HTTPS

Choose one of the two.

**Behind a proxy**, if you have one or use the container. The proxy takes care of the certificate. With [Caddy](https://caddyserver.com), this is all:

```
files.example.ch {
    reverse_proxy 127.0.0.1:8717
}
```

The proxy has to pass on the name in the `Host` header. It also has to say who is asking, in `X-Forwarded-For`, and must not pass on what a visitor wrote there. Otherwise, somebody who guesses passwords can pretend to be a new person every time. Caddy does both by itself. For nginx, this belongs to it:

```nginx
location / {
    proxy_pass http://127.0.0.1:8717;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $remote_addr;
    client_max_body_size 0;
    proxy_request_buffering off;
}
```

The last two lines are for large uploads. Nobody but the proxy should reach the port of Mountli, so leave it on `127.0.0.1`, or in a network where only the two of them are.

**With its own certificate**, if there is no proxy:

```bash
mountli serve --listen 0.0.0.0:443 --address https://files.example.ch \
  --certificate fullchain.pem --key privkey.pem
```

If you take another port than 443, it belongs to the address as well, such as `https://files.example.ch:8443`. Mountli reads the certificate when it starts, so start it again after a renewal.

## As a program

```bash
mountli password
mountli serve --address https://files.example.ch
```

This listens on `127.0.0.1:8717` for a proxy on the same machine. With `--no-folders`, Mountli shows nothing in the file system and only answers browsers. `mountli password` can be used while it runs, and then everybody has to sign in again.

## Options

| Option | |
|---|---|
| `--address <URL>` | The address that people type. Mountli answers under no other one. The variable `MOUNTLI_ADDRESS` does the same. |
| `--listen <IP:PORT>` | Where to listen, if `127.0.0.1` is not enough |
| `--certificate <FILE>`, `--key <FILE>` | For HTTPS without a proxy, as PEM files |
| `--proxy` | Says that a proxy in front takes care of HTTPS, where Mountli cannot know it. The container sets this for you. |
| `--only <NAME>` | Shows only this location. Can be given more than once. Locations and settings can then not be changed in the browser. |
| `--read-only` | Files can be seen and downloaded, and nothing can be changed |

Photos for the family, and nothing else:

```bash
mountli serve --address https://photos.example.ch --only Photos --read-only
```

## Backup

Stop Mountli and copy the data folder. It contains your locations and the encrypted logins, and changes that are not on the server yet. Copy the key as well, and keep it in another place.

## Updating

Build or pull the new image and start it again. The database is brought up to date by itself. The way back is a copy of the data folder from before, because an older version does not open newer data.
