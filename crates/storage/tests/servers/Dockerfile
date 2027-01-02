# Old friends in one container: SSH, two FTP servers that understand different commands, WebDAV and Samba.
# Only for tests. The passwords are public, so it must never listen on anything but this computer.
FROM ubuntu:24.04
# Ubuntu allows only one FTP server at a time, so the second one is only unpacked.
RUN apt-get update -qq \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
    apache2 apache2-utils libwrap0 openssh-server proftpd-core proftpd-mod-crypto samba samba-vfs-modules ssl-cert >/dev/null \
 && cd /tmp && apt-get download -qq vsftpd && dpkg -x vsftpd_*.deb / && rm vsftpd_*.deb \
 && rm -rf /var/lib/apt/lists/*
RUN useradd --create-home --shell /bin/bash anna && echo 'anna:public' | chpasswd \
 && mkdir -p /run/sshd /run/proftpd /run/samba /var/run/vsftpd/empty /srv/dav /srv/smb /home/anna/.ssh \
 && chown www-data /srv/dav && chown anna /srv/smb \
 && printf 'public\npublic\n' | smbpasswd -s -a anna >/dev/null \
 && htpasswd -bc /etc/apache2/dav.password anna public \
 && a2enmod -q dav dav_fs auth_basic >/dev/null \
 && printf 'Listen 8724\n' > /etc/apache2/ports.conf
COPY apache.conf /etc/apache2/sites-enabled/000-default.conf
COPY smb.conf /etc/samba/smb.conf
COPY vsftpd.conf proftpd.conf start.sh links.sh /etc/mountli/
RUN chmod +x /etc/mountli/*.sh
CMD ["/etc/mountli/start.sh"]
