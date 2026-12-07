#!/bin/bash
# Runs one installed entry point with loopback-only test settings.
set -eu
service=${1:-orchestrator}
case "$service" in
  orchestrator) route=/api/status ;;
  identity) route=/.well-known/openid-configuration ;;
  webhooks) route=/swagger/index.html ;;
  catalog) route=/health ;;
  *) echo 'Expected orchestrator, identity, webhooks or catalog' >&2; exit 2 ;;
esac

scratch=$(mktemp -d)
pid=
cleanup() {
  if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT
if [ "$service" = identity ]; then
  export EncryptionSettings__EncryptionKey=$(openssl rand -base64 32)
  export AppSettings__DatabaseProtectionSettings__EncryptionKey2021=$(openssl rand -base64 32)
  export cert_password=$(openssl rand -hex 16)
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=localhost \
    -keyout "$scratch/key" -out "$scratch/cert" > /dev/null 2>&1
  openssl pkcs12 -export -inkey "$scratch/key" -in "$scratch/cert" \
    -out "$scratch/identity.pfx" -passout env:cert_password
  export AppSettings__SigningCredentialSettings__FileLocation__SigningCredential__FilePath="$scratch/identity.pfx"
  export AppSettings__SigningCredentialSettings__FileLocation__SigningCredential__Password="$cert_password"
fi

/bin/sh /usr/local/bin/uipath-probe "$service" &
pid=$!
for ((attempt=0; attempt<25; attempt++)); do
  if ! kill -0 "$pid" 2>/dev/null; then
    code=0
    wait "$pid" || code=$?
    pid=
    echo "$service exited with code $code before an HTTP 200 from $route" >&2
    exit 1
  fi
  if status=$(timeout 2 bash -ec '
    exec 3<>/dev/tcp/127.0.0.1/8080
    printf "GET %s HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n" "$1" >&3
    IFS=" " read -r proto code rest <&3
    printf "%s" "$code"
  ' -- "$route" 2>/dev/null) && [[ "$status" = 200 ]]; then
    echo "$service GET $route -> HTTP 200"
    exit 0
  fi
  sleep 1
done
echo "$service GET $route -> ${status:-no HTTP response} within the probe window" >&2
exit 1
