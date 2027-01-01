#!/bin/sh
# The public key for anna comes from outside, see servers.sh.
set -e
chown -R anna:anna /home/anna
chmod 700 /home/anna/.ssh
/usr/sbin/sshd -p 8722 -o MaxStartups=100 -o MaxSessions=20
proftpd -c /etc/mountli/proftpd.conf
chown root:root /etc/mountli/vsftpd.conf
vsftpd /etc/mountli/vsftpd.conf &
smbd --daemon
exec apachectl -D FOREGROUND
