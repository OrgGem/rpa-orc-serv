#!/bin/sh
# Run with an empty private output directory mounted at /output.
set -eu
umask 077
kind=${1:?Pass backend or signing}
name=${2:-orchestrator}
output=${3:-/output}
case "$kind" in backend|signing) ;; *) exit 2 ;; esac
case "$name" in ''|*[!a-zA-Z0-9.-]*) echo "Invalid DNS name" >&2; exit 2 ;; esac
for file in ca.pem tls.pfx pfx-password; do
  if [ -e "$output/$file" ]; then echo "Output already exists: $file" >&2; exit 1; fi
done
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
openssl rand -hex 32 > pfx-password
printf '[req]\ndistinguished_name=dn\n[dn]\n' > req.cnf
if [ "$kind" = backend ]; then
  openssl req -config req.cnf -new -x509 -newkey rsa:3072 -nodes -sha256 -days 1095 -subj '/CN=UiPath Backend Lab CA' \
    -addext 'subjectKeyIdentifier=hash' \
    -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' -addext 'keyUsage=critical,keyCertSign,cRLSign' \
    -keyout issuer.key -out ca.pem
  openssl req -new -newkey rsa:2048 -nodes -subj "/CN=$name" -keyout leaf.key -out leaf.csr
  printf '%s\n' 'basicConstraints=critical,CA:FALSE' 'keyUsage=critical,digitalSignature,keyEncipherment' \
    'extendedKeyUsage=serverAuth' "subjectAltName=DNS:$name,DNS:localhost,IP:127.0.0.1" > extensions
  openssl x509 -req -in leaf.csr -CA ca.pem -CAkey issuer.key -CAcreateserial -days 397 -sha256 \
    -extfile extensions -out leaf.pem
  openssl verify -CAfile ca.pem -verify_hostname "$name" leaf.pem
else
  openssl req -config req.cnf -new -x509 -newkey rsa:3072 -nodes -sha256 -days 1095 -subj '/CN=UiPath Lab Identity Signing' \
    -addext 'basicConstraints=critical,CA:FALSE' -addext 'keyUsage=critical,digitalSignature' \
    -keyout leaf.key -out leaf.pem
  cp leaf.pem ca.pem
fi
openssl pkcs12 -export -inkey leaf.key -in leaf.pem -out tls.pfx -passout file:pfx-password
# The app runs as UID 65534. Only public CA material is mounted into Nginx.
install -o 65534 -g 65534 -m 0400 tls.pfx pfx-password "$output/"
install -m 0444 ca.pem "$output/"
