# Linux

<Status is="works">

Folders you can write to work. There is no finished package yet, so you [build Mountli yourself](/guide/try-it).

</Status>

Your locations are folders under `~/Mountli`. They work in every program, also in the terminal and in containers that can see your home folder.

## How it works

Mountli uses FUSE 3, which allows a normal user to provide a file system. Most distributions have it installed already.

```bash
sudo apt install fuse3        # Debian, Ubuntu
sudo dnf install fuse3        # Fedora
sudo pacman -S fuse3          # Arch
```

The app shows your locations as long as it runs, also when its window is closed. It can start when you log in.

## Local copies

Linux has no built-in management for such copies, so Mountli does it within a limit you set for each location. When it is reached, the files you have not used for the longest time make room. Changes that are not on the server yet never do.

## Without a desktop

On a server, `mountli` does everything on the [command line](/guide/command-line). To run it as a service of your user, write this into `~/.config/systemd/user/mountli.service`:

```ini
[Unit]
Description=Mountli

[Service]
ExecStart=%h/.local/bin/mountli run
Environment=MOUNTLI_KEY_FILE=%h/.config/mountli.key
Restart=on-failure

[Install]
WantedBy=default.target
```

Then start it. The second command lets your folders be there before you log in:

```bash
systemctl --user enable --now mountli
loginctl enable-linger
```

The variable `MOUNTLI_FOLDERS` names another place for the folders than `~/Mountli`.

## What to know

- Status signs in the file managers of GNOME and KDE need a small extension each. They come after 0.1.
- Other users of the computer, `root` included, cannot look into your locations. This is a rule of FUSE, and Mountli leaves it on.
- **The trash:** file managers put what you delete into a hidden folder `.Trash-…` in your location, and that one stays on this computer. The file is on the server until you empty the trash, so other devices still see it. **Delete permanently**, and `rm` in the terminal, delete it on the server at once.
- Programs that watch a folder for changes see those made through this computer. Changes from elsewhere are not reported by FUSE.
