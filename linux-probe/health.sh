#!/bin/sh
set -eu
ca=/run/uipath-lab/ca.pem
if [ -d /run/uipath-backend-tls ]; then ca=/run/uipath-backend-tls/ca.pem; fi
check() {
  name=${UIPATH_UPSTREAM_TLS_NAME:-localhost}
  status=$(printf 'GET %s HTTP/1.1\r\nHost: %s:%s\r\nConnection: close\r\n\r\n' "$2" "$name" "$1" |
    timeout 4 openssl s_client -quiet -connect "127.0.0.1:$1" -servername "$name" \
      -verify_hostname "$name" -verify_return_error -CAfile "$ca" 2>/dev/null |
    head -n 1)
  case "$status" in
    'HTTP/1.1 200 '*) ;;
    *) echo "GET $1$2 failed: ${status:-no response}" >&2; exit 1 ;;
  esac
}
check "${UIPATH_ORCH_PORT:-18443}" /api/status
check "${UIPATH_IDENTITY_PORT:-18444}" "${UIPATH_IDENTITY_PATH:-/identity}/.well-known/openid-configuration"
check 18445 /swagger/index.html
check 18446 /health
