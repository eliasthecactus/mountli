#!/usr/bin/env bash
# Starts real servers in containers and runs the tests for every storage against them.
#
#   crates/storage/tests/servers.sh          SSH, FTP, WebDAV and Samba
#   crates/storage/tests/servers.sh all      with Nextcloud, S3, Azure and Google's storage, which are bigger downloads
#   crates/storage/tests/servers.sh stop     removes the containers
set -euo pipefail
cd "$(dirname "$0")"
work="${CARGO_TARGET_DIR:-$(git rev-parse --show-toplevel)/target}/test-servers"
names=(mountli-test-classic mountli-test-rustfs mountli-test-seaweed mountli-test-azure mountli-test-gcs mountli-test-nextcloud)
# Versions of Alpine with another Samba than the one of Ubuntu.
read -ra alpines <<<"${MOUNTLI_TEST_ALPINE:-3.21 3.23}"
for version in "${alpines[@]}"; do names+=("mountli-test-samba-$version"); done
stop() { docker rm --force --volumes "${names[@]}" >/dev/null 2>&1 || true; }
if [ "${1:-}" = stop ]; then stop; exit; fi

wait_for() {
  for _ in $(seq 120); do
    if curl --silent --output /dev/null --max-time 2 "$1"; then return; fi
    sleep 1
  done
  echo "No answer from $1" >&2
  exit 1
}

stop
mkdir -p "$work"
[ -f "$work/key" ] || ssh-keygen -q -t ed25519 -N 'a phrase' -C test -f "$work/key"
docker build --quiet --tag mountli-test-classic servers >/dev/null
# An FTP server needs a port for every list and every file, and the system keeps each of them for a minute.
docker run --detach --name mountli-test-classic --sysctl net.ipv4.tcp_max_tw_buckets=50 -p 127.0.0.1:8721-8725:8721-8725 -p 127.0.0.1:8740-8759:8740-8759 -p 127.0.0.1:21100-21499:21100-21499 \
  mountli-test-classic >/dev/null
docker cp "$work/key.pub" mountli-test-classic:/home/anna/.ssh/authorized_keys >/dev/null 2>&1
docker exec mountli-test-classic chown anna /home/anna/.ssh/authorized_keys
wait_for http://127.0.0.1:8724/

key=$(awk '{printf "%s\\n", $0}' "$work/key")
servers='
  {"name": "WebDAV of Apache", "provider": "webdav",
   "options": {"address": "http://127.0.0.1:8724/", "user": "anna"}, "secrets": {"password": "public"}},
  {"name": "SSH with a password", "provider": "sftp",
   "options": {"host": "127.0.0.1:8722", "user": "anna"}, "secrets": {"password": "public"}},
  {"name": "SSH with a key", "provider": "sftp",
   "options": {"host": "127.0.0.1:8722", "user": "anna", "folder": "/home/anna"},
   "secrets": {"key": "'"$key"'", "passphrase": "a phrase"}},
  {"name": "FTP of vsftpd", "provider": "ftp",
   "options": {"host": "127.0.0.1:8721", "user": "anna", "folder": "/home/anna", "encryption": "none"},
   "secrets": {"password": "public"}},
  {"name": "FTP of ProFTPD", "provider": "ftp",
   "options": {"host": "127.0.0.1:8723", "user": "anna", "folder": "/home/anna", "encryption": "none"},
   "secrets": {"password": "public"}},
  {"name": "Samba", "provider": "smb",
   "options": {"host": "127.0.0.1:8725", "user": "anna", "share": "files"}, "secrets": {"password": "public"}},
  {"name": "Samba behind a link", "provider": "smb",
   "options": {"host": "127.0.0.1:8725", "user": "anna", "share": "files", "folder": "Behind a link"},
   "secrets": {"password": "public"}},
  {"name": "Samba, always encrypted", "provider": "smb",
   "options": {"host": "127.0.0.1:8725", "user": "anna", "share": "files", "encryption": "always"},
   "secrets": {"password": "public"}}'

port=8725
for version in "${alpines[@]}"; do
  port=$((port + 1))
  docker build --quiet --tag "mountli-test-samba-$version" --build-arg "ALPINE=$version" --file servers/samba.Dockerfile servers >/dev/null
  docker run --detach --name "mountli-test-samba-$version" -e "ALPINE=$version" --tmpfs "/srv/smb/Disk one" --tmpfs "/srv/smb/Disk two" -p "127.0.0.1:$port:8725" "mountli-test-samba-$version" >/dev/null
  servers+=',
  {"name": "Samba of Alpine '"$version"'", "provider": "smb",
   "options": {"host": "127.0.0.1:'"$port"'", "user": "anna", "share": "files"}, "secrets": {"password": "public"}},
  {"name": "Samba of Alpine '"$version"' behind a link", "provider": "smb",
   "options": {"host": "127.0.0.1:'"$port"'", "user": "anna", "share": "files", "folder": "Behind a link"},
   "secrets": {"password": "public"}}'
done

if [ "${1:-}" = all ]; then
  docker run --detach --name mountli-test-rustfs -p 127.0.0.1:8731:9000 \
    -e RUSTFS_ACCESS_KEY=mountli -e RUSTFS_SECRET_KEY=public-password rustfs/rustfs:latest >/dev/null
  docker run --detach --name mountli-test-seaweed -p 127.0.0.1:8735:8333 \
    -e AWS_ACCESS_KEY_ID=mountli -e AWS_SECRET_ACCESS_KEY=public-password \
    chrislusf/seaweedfs:latest server -dir=/data -s3 >/dev/null
  docker run --detach --name mountli-test-azure -p 127.0.0.1:8732:10000 \
    mcr.microsoft.com/azure-storage/azurite azurite-blob --blobHost 0.0.0.0 --skipApiVersionCheck >/dev/null
  docker run --detach --name mountli-test-gcs -p 127.0.0.1:8733:8733 \
    fsouza/fake-gcs-server -backend memory -scheme http -port 8733 -external-url http://127.0.0.1:8733 >/dev/null
  docker run --detach --name mountli-test-nextcloud -p 127.0.0.1:8734:80 \
    -e SQLITE_DATABASE=nextcloud -e NEXTCLOUD_ADMIN_USER=anna -e NEXTCLOUD_ADMIN_PASSWORD=public-password \
    -e NEXTCLOUD_TRUSTED_DOMAINS=127.0.0.1 nextcloud:stable-apache >/dev/null
  wait_for http://127.0.0.1:8732/
  wait_for http://127.0.0.1:8733/storage/v1/b
  wait_for http://127.0.0.1:8734/status.php
  for port in 8731 8735; do
    for _ in $(seq 120); do
      curl --silent --fail --output /dev/null --aws-sigv4 aws:amz:us-east-1:s3 --user mountli:public-password \
        --request PUT "http://127.0.0.1:$port/files" && break
      sleep 1
    done
  done
  # One of the two keeps earlier versions.
  curl --silent --fail --output /dev/null --aws-sigv4 aws:amz:us-east-1:s3 --user mountli:public-password --request PUT \
    --data '<VersioningConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Status>Enabled</Status></VersioningConfiguration>' \
    "http://127.0.0.1:8731/files?versioning="
  curl --silent --fail --output /dev/null -H 'Content-Type: application/json' \
    --data '{"name": "files", "versioning": {"enabled": true}}' \
    http://127.0.0.1:8733/storage/v1/b
  # Every copy of Azurite has this account and this key. They are in its documentation.
  azure='"account": "devstoreaccount1", "address": "http://127.0.0.1:8732/devstoreaccount1"'
  azure_key='Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw=='
  docker exec mountli-test-azure node -e '
    const { createHmac } = require("crypto"), [key] = process.argv.slice(1);
    const date = new Date().toUTCString(), version = "2021-12-02", name = "devstoreaccount1";
    const text = `PUT\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:${date}\nx-ms-version:${version}\n/${name}/${name}/files\nrestype:container`;
    const sign = createHmac("sha256", Buffer.from(key, "base64")).update(text).digest("base64");
    const headers = { "x-ms-date": date, "x-ms-version": version, Authorization: `SharedKey ${name}:${sign}` };
    fetch(`http://127.0.0.1:10000/${name}/files?restype=container`, { method: "PUT", headers })
      .then((answer) => process.exit(answer.status === 201 ? 0 : 1));' "$azure_key"
  # The server answers before it has an account.
  for _ in $(seq 120); do
    docker exec --user www-data mountli-test-nextcloud php occ user:setting anna files quota "5 GB" >/dev/null 2>&1 && break
    sleep 1
  done
  servers+=',
  {"name": "S3 of RustFS", "provider": "s3", "versions": true,
   "options": {"address": "http://127.0.0.1:8731", "bucket": "files", "folder": "a folder", "user": "mountli"},
   "secrets": {"password": "public-password"}},
  {"name": "S3 of SeaweedFS", "provider": "s3",
   "options": {"address": "http://127.0.0.1:8735", "bucket": "files", "user": "mountli"},
   "secrets": {"password": "public-password"}},
  {"name": "Azure", "provider": "azure", "options": {'"$azure"', "container": "files"},
   "secrets": {"password": "'"$azure_key"'"}},
  {"name": "Google Cloud Storage", "provider": "gcs", "versions": true, "gap": true,
   "options": {"address": "http://127.0.0.1:8733", "bucket": "files"}, "secrets": {}},
  {"name": "Nextcloud", "provider": "webdav", "versions": true,
   "options": {"address": "http://127.0.0.1:8734/remote.php/dav/files/anna", "user": "anna"},
   "secrets": {"password": "public-password"}}'
fi
echo "[$servers]" > "$work/servers.json"
MOUNTLI_TEST_SERVERS="$work/servers.json" cargo test --no-fail-fast -p mountli-storage -p mountli-files --test servers -- --ignored --nocapture
