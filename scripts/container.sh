#!/usr/bin/env bash
# Builds the container and uses it as people would: a password first, then a visitor through a proxy.
set -euo pipefail
cd "$(dirname "$0")/.."
name=mountli-test-container
data=$(mktemp -d)
mkdir "$data/data" "$data/key"
chmod 777 "$data/data" "$data/key"
trap 'docker rm -f $name >/dev/null 2>&1 || true' EXIT

image=${1:-mountli-test}
[ $# -gt 0 ] || docker build -t "$image" .
mountli() {
  docker run "${@:2}" --read-only --cap-drop ALL --security-opt no-new-privileges:true --tmpfs /tmp \
    -e MOUNTLI_ADDRESS=https://files.example.ch -v "$data/data:/data" -v "$data/key:/key" "$image" $1
}

if mountli "" --rm; then
  echo "It started without a password." && exit 1
fi
echo "a long enough password" | mountli password --rm -i
mountli "" -d --name $name -p 127.0.0.1:18717:8717 >/dev/null

ask() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
for _ in $(seq 50); do
  [ "$(ask -H 'Host: files.example.ch' http://127.0.0.1:18717/)" = 200 ] && break
  sleep 0.2
done
check() {
  [ "$1" = "$2" ] || { echo "$3: $1 instead of $2" && docker logs $name && exit 1; }
}
page=(-H 'Host: files.example.ch' -H 'Origin: https://files.example.ch' -H 'Content-Type: application/json')
check "$(ask http://127.0.0.1:18717/)" 403 "another name"
check "$(ask "${page[@]}" -d '{}' http://127.0.0.1:18717/api/call/overview)" 401 "no session"
check "$(ask "${page[@]}" -d '{"password":"a wrong password"}' http://127.0.0.1:18717/api/session)" 401 "wrong password"
check "$(ask "${page[@]}" -d '{"password":"a long enough password"}' http://127.0.0.1:18717/api/session)" 204 "password"
# A container is stopped with this signal, and has ten seconds.
before=$(date +%s)
docker stop $name >/dev/null
[ $(($(date +%s) - before)) -lt 8 ] || { echo "It did not end by itself." && exit 1; }
echo "The container works."
