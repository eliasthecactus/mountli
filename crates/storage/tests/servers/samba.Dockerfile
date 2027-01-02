# Another version of Samba, as they differ in what they say about links. Every version of Alpine keeps its own.
# Only for tests. The password is public, so it must never listen on anything but this computer.
ARG ALPINE
FROM alpine:${ALPINE}
RUN apk add --no-cache samba >/dev/null \
 && adduser -D anna && mkdir -p /srv/smb && printf 'public\npublic\n' | smbpasswd -s -a anna >/dev/null
COPY smb.conf /etc/samba/smb.conf
COPY links.sh /etc/mountli/
CMD ["sh", "-c", "mkdir -p '/srv/smb/Somewhere else/Place' && ln -s 'Somewhere else/Place' '/srv/smb/Behind a link' && sh /etc/mountli/links.sh /srv/smb \"Samba of Alpine $ALPINE\" && sh /etc/mountli/links.sh '/srv/smb/Somewhere else/Place' \"Samba of Alpine $ALPINE behind a link\" && chown -R anna:anna /srv/smb && smbd --version && exec smbd --foreground --no-process-group"]
