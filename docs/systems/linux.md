# Linux

<Status is="planned" in="0.1">

A first try for reading works today, with [`mountli mount`](/guide/command-line#mount).

</Status>

Your locations are folders under `~/Mountli`. They work in every program, also in the terminal and in containers that can see your home folder.

## How it works

Mountli uses FUSE 3, which allows a normal user to provide a file system. Most distributions have it installed already.

```bash
sudo apt install fuse3        # Debian, Ubuntu
sudo dnf install fuse3        # Fedora
sudo pacman -S fuse3          # Arch
```

A small program, the agent, runs as a service of your user:

```bash
systemctl --user status mountli
```

## Local copies

Linux has no built-in management for such copies, so Mountli does it within a limit you set for each location. When it is reached, the files you have not used for the longest time make room. Changes that are not on the server yet never do.

## Without a desktop

On a server, `mountli` does everything on the [command line](/guide/command-line). For your folders to be there before you log in:

```bash
loginctl enable-linger
```

## What to know

- Status signs in the file managers of GNOME and KDE need a small extension each. They come after 0.1.
- Other users of the computer, `root` included, cannot look into your locations. This is a rule of FUSE, and Mountli leaves it on.
- Programs that watch a folder for changes see those made through this computer. Changes from elsewhere are not reported by FUSE.
