#!/bin/bash
set -eu

tls=/run/uipath-lab
if [[ -d /run/uipath-backend-tls ]]; then tls=/run/uipath-backend-tls; fi
if [[ ! -s "$tls/tls.pfx" || ! -s "$tls/pfx-password" ]]; then
  echo "Mount the lab configuration and TLS certificate using compose.yaml" >&2
  exit 2
fi
export ASPNETCORE_Kestrel__Certificates__Default__Path="$tls/tls.pfx"
ASPNETCORE_Kestrel__Certificates__Default__Password=$(cat "$tls/pfx-password")
export ASPNETCORE_Kestrel__Certificates__Default__Password
export SSL_CERT_FILE=/tmp/uipath-lab-trust.pem
cat /etc/ssl/certs/ca-certificates.crt > "$SSL_CERT_FILE"
cas=("$tls/ca.pem" /run/uipath-public-ca.pem)
if [[ "${UIPATH_MOUNTED_SIGNER:-}" != true && "$tls" != /run/uipath-lab ]]; then
  cas+=(/run/uipath-lab/ca.pem)
fi
for ca in "${cas[@]}"; do
  if [[ -f "$ca" ]]; then printf '\n' >> "$SSL_CERT_FILE"; cat "$ca" >> "$SSL_CERT_FILE"; fi
done
export HOME=/var/lib/uipath
mkdir -p "$HOME/storage"
if [[ -d /run/uipath-base ]]; then
  /usr/local/bin/uipath-render-config
fi

pids=()
stop() {
  trap - TERM INT
  kill "${pids[@]}" 2>/dev/null || true
  wait || true
}
trap 'stop; exit 0' TERM INT
if [[ -n "${UIPATH_LOOPBACK_PROXY:-}" && "${UIPATH_PUBLIC_HOST:-localhost}" == localhost ]]; then
  python3.11 /usr/local/lib/uipath-forward.py "$UIPATH_LOOPBACK_PROXY" --port "$UIPATH_PUBLIC_PORT" &
  pids+=("$!")
fi
start() {
  ASPNETCORE_URLS="$2" /bin/sh /usr/local/bin/uipath-probe "$1" &
  pids+=("$!")
}
start identity "https://0.0.0.0:${UIPATH_IDENTITY_PORT:-18444}"
start catalog https://127.0.0.1:18446
start webhooks https://127.0.0.1:18445
start orchestrator "https://0.0.0.0:${UIPATH_ORCH_PORT:-18443}"
code=0
wait -n || code=$?
echo "A UiPath service exited (code $code); shutting down the lab." >&2
stop
if [ "$code" -eq 0 ]; then code=1; fi
exit "$code"
