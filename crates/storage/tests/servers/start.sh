#!/bin/sh
# The public key for anna comes from outside, see servers.sh.
set -e
chmod 700 /home/anna/.ssh
# What a test finds on servers that know links. Each one has its own, because they all run at the same time.
links() {
  for name in "$@"; do
    mkdir -p "$top/Links of $name/Other/Deep" "$top/Links of $name/Folder/Real"
    echo stays >"$top/Links of $name/Other/Deep/File.txt"
    echo goes >"$top/Links of $name/Folder/Real/File.txt"
    ln -s Other "$top/Links of $name/Linked"
    ln -s ../Other "$top/Links of $name/Folder/Inside"
    ln -s . "$top/Links of $name/Folder/Itself"
    ln -s Real "$top/Links of $name/Folder/Next"
  done
}
top=/home/anna links "SSH with a password" "SSH with a key" "FTP of vsftpd" "FTP of ProFTPD"
top=/srv/smb links "Samba" "Samba, always encrypted"
chown -R anna:anna /home/anna /srv/smb
/usr/sbin/sshd -p 8722 -o MaxStartups=100 -o MaxSessions=20
proftpd -c /etc/mountli/proftpd.conf
chown root:root /etc/mountli/vsftpd.conf
vsftpd /etc/mountli/vsftpd.conf &
smbd --daemon
exec apachectl -D FOREGROUND
