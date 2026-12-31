# Run it on a server

<Status is="planned" in="0.3">

Today, `mountli serve` accepts only the computer it runs on. The commands below show the design and do not work yet.

</Status>

## As a container

```yaml
# compose.yaml
services:
  mountli:
    image: ghcr.io/eliasthecactus/mountli:0.3
    restart: unless-stopped
    user: "1000:1000"
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    ports: ["127.0.0.1:8717:8717"]
    volumes: ["./data:/data"]
    tmpfs: ["/tmp"]
```

The container needs no special rights, because it mounts nothing. Everything it has to remember is in `./data`.

Set the password before the first visitor arrives:

```bash
docker compose run --rm mountli password
```

## As a program

The release contains one single file for Linux on x64 and ARM64. It needs nothing else.

```bash
mountli password
mountli serve --port 8717
```

## HTTPS

Over a network, the web client wants HTTPS. Choose one of the two:

**Behind a proxy** that you already have. Mountli stays on `127.0.0.1`, and the proxy takes care of the certificate. With [Caddy](https://caddyserver.com), this is all:

```
files.example.ch {
    reverse_proxy 127.0.0.1:8717
}
```

Tell Mountli its public address, so that it can refuse every other one:

```bash
mountli serve --address https://files.example.ch
```

**With its own certificate**, if there is no proxy:

```bash
mountli serve --listen 0.0.0.0:8717 --address https://files.example.ch \
  --certificate cert.pem --key key.pem
```

Without a password, or without HTTPS, Mountli does not start on an address that others can reach.

## Backup

Stop Mountli and copy the data folder. It contains your locations and the encrypted logins, and changes that are not on the server yet. The key to the logins is not in it, see [Keep it safe](./security#where-the-key-is).

## Updating

Pull the new image and start it again. The database is brought up to date by itself. The way back is a copy of the data folder from before, because an older version does not open newer data.
