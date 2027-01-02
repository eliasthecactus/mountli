#!/bin/sh
# The public key for anna comes from outside, see servers.sh.
set -e
chmod 700 /home/anna/.ssh
/etc/mountli/links.sh /home/anna "SSH with a password" "SSH with a key" "FTP of vsftpd" "FTP of ProFTPD"
/etc/mountli/links.sh /srv/smb "Samba" "Samba, always encrypted"
# A location can begin behind a link, and there nothing is a link only because of that.
mkdir -p "/srv/smb/Somewhere else/Place"
ln -s "Somewhere else/Place" "/srv/smb/Behind a link"
/etc/mountli/links.sh "/srv/smb/Somewhere else/Place" "Samba behind a link"
chown -R anna:anna /home/anna /srv/smb
/usr/sbin/sshd -p 8722 -o MaxStartups=100 -o MaxSessions=20
proftpd -c /etc/mountli/proftpd.conf
chown root:root /etc/mountli/vsftpd.conf
vsftpd /etc/mountli/vsftpd.conf &
smbd --daemon
exec apachectl -D FOREGROUND
