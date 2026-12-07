#!/usr/local/bin/python3.11
"""Prepare the ALB deployment's persistent certificates before starting UiPath."""
import fcntl
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


CONFIG = Path("/root/uipath-config")
RUN = Path("/run")
UID = 65534
# Runtime names are also the names used in the old per-certificate directories.
BUNDLES = {
    "backend": {"tls.pfx": "backend-tls.pfx", "pfx-password": "backend-tls.password", "ca.pem": "backend-ca.pem"},
    "signing": {"tls.pfx": "identity-signing.pfx", "pfx-password": "identity-signing.password", "ca.pem": "identity-signing.pem"},
}


def openssl(*args, data=None):
    return subprocess.run(["openssl", *args], input=data, stdout=subprocess.PIPE, check=True).stdout


def recover(pending, names):
    """Only a fully prepared bundle may publish files. Resume interrupted renames."""
    if not pending.exists():
        return
    ready = pending / "ready"
    for name in names:
        staged = pending / name
        if not staged.exists():
            continue
        target = CONFIG / name
        if ready.exists() and not target.exists():
            staged.rename(target)
        else:
            if ready.exists() and staged.read_bytes() != target.read_bytes():
                raise ValueError(f"Conflict with staged {name}; check the existing certificate set")
            staged.unlink()
    ready.unlink(missing_ok=True)
    pending.rmdir()


def legacy_directory(kind):
    name = "backend-tls" if kind == "backend" else "identity-signing"
    old = os.environ.get(f"UIPATH_LEGACY_{kind.upper()}_DIR")
    if old:
        host_root = Path(os.environ["UIPATH_HOST_CONFIG_DIR"].replace("\\", "/"))
        try:
            name = Path(os.path.normpath(old.replace("\\", "/"))).relative_to(host_root)
        except ValueError:
            raise ValueError(f"Copy the existing {kind} certificate set from {old} to its flat filenames before starting") from None
    return CONFIG / name


def validate(directory, kind, hostname, scratch):
    password = "file:" + str(directory / "pfx-password")
    pfx = directory / "tls.pfx"
    args = ("pkcs12", "-in", pfx, "-passin", password)
    cert = openssl("x509", "-outform", "PEM", data=openssl(*args, "-clcerts", "-nokeys"))
    public_key = openssl("x509", "-pubkey", "-noout", data=cert)
    private_key = openssl(*args, "-nocerts", "-nodes")
    if openssl("pkey", "-pubout", data=private_key) != public_key:
        raise ValueError(f"{kind}: PFX certificate and private key do not match")
    pem = directory / "ca.pem"
    if kind == "backend":
        chain = openssl(*args, "-cacerts", "-nokeys")
        intermediate = []
        if b"-----BEGIN CERTIFICATE-----" in chain:
            chain_file = scratch / "chain.pem"
            chain_file.write_bytes(chain)
            intermediate = ["-untrusted", chain_file]
        for dns in {hostname, "localhost"}:
            openssl("verify", "-CAfile", pem, *intermediate, "-purpose", "sslserver", "-verify_hostname", dns, data=cert)
    else:
        openssl("x509", "-noout", "-checkend", "0", data=cert)
        if pem.exists() and openssl("x509", "-in", pem, "-outform", "PEM") != cert:
            raise ValueError("identity-signing.pem does not match identity-signing.pfx")
        pem.write_bytes(cert)


def prepare_bundle(kind, hostname, scratch):
    names = BUNDLES[kind]
    pending = CONFIG / f".uipath-{kind}.pending"
    recover(pending, names.values())
    runtime = RUN / ("uipath-backend-tls" if kind == "backend" else "uipath-lab")
    runtime.mkdir(exist_ok=True)
    present = {key: CONFIG / flat for key, flat in names.items() if (CONFIG / flat).exists()}
    files = present.copy()
    action = "reused"
    if not files:
        old = legacy_directory(kind)
        if any((old / key).exists() for key in names):
            files = {key: old / key for key in names if (old / key).is_file()}
            # In older signer layouts ca.pem could be the issuer, not the signing leaf.
            if kind == "signing":
                files.pop("ca.pem", None)
            action = "imported"
        else:
            generated = scratch / kind
            generated.mkdir()
            subprocess.run(["/usr/local/bin/uipath-issue-cert", kind, hostname, generated],
                           env={**os.environ, "TMPDIR": str(scratch)}, check=True)
            files = {key: generated / key for key in names}
            action = "created"
    required = names.keys() if kind == "backend" else ("tls.pfx", "pfx-password")
    for key in required:
        if key not in files or not files[key].is_file():
            raise ValueError(f"Incomplete {kind} set: restore {names[key]}")
    for key, source in files.items():
        shutil.copyfile(source, runtime / key)
    password = runtime / "pfx-password"
    password.write_bytes(password.read_bytes().rstrip(b"\r\n"))
    if not password.stat().st_size:
        raise ValueError(f"Empty password for {kind}")
    validate(runtime, kind, hostname, scratch)
    if len(present) != len(names):
        pending.mkdir(mode=0o700)
        for key, flat in names.items():
            if key not in present:
                # Preserve the original PFX/password bytes during layout migration.
                src = files.get(key, runtime / key)
                shutil.copyfile(src, pending / flat)
                (pending / flat).chmod(0o644 if key == "ca.pem" else 0o600)
        (pending / "ready").touch()
        recover(pending, names.values())
    os.chown(runtime, 0, UID)
    runtime.chmod(0o750)
    for key in names:
        os.chown(runtime / key, 0, UID)
        (runtime / key).chmod(0o440)
    print(f"{kind}: {action} {names['tls.pfx']}", flush=True)
    return runtime


def register_ca(pem):
    trust = Path("/usr/local/share/ca-certificates/uipath-backend")
    trust.mkdir(mode=0o755, exist_ok=True)
    trust.chmod(0o755)
    certs = re.findall(rb"-----BEGIN CERTIFICATE-----.*?-----END CERTIFICATE-----", pem.read_bytes(), re.S)
    if not certs:
        raise ValueError("backend-ca.pem contains no PEM certificate")
    wanted = set()
    for i, cert in enumerate(certs):
        anchor = trust / f"uipath-backend-{i}.crt"
        anchor.write_bytes(openssl("x509", "-outform", "PEM", data=cert))
        anchor.chmod(0o644)
        wanted.add(anchor)
    for stale in set(trust.glob("uipath-backend-*.crt")) - wanted:
        stale.unlink()
    # The system bundle and hashed certificate directory must remain readable by the app.
    os.umask(0o022)
    subprocess.run(["update-ca-certificates", "--fresh"], check=True)


def main():
    hostname = os.environ.get("UIPATH_UPSTREAM_TLS_NAME", "orchestrator")
    if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9.-]*", hostname):
        raise ValueError("Invalid backend DNS name")
    original_mask = os.umask(0o077)
    base = RUN / "uipath-base"
    base.mkdir(exist_ok=True)
    os.chown(base, 0, UID)
    base.chmod(0o750)
    for name in ("orchestrator.config", "identity.json", "catalog.json", "webhooks.json"):
        dest = base / name
        shutil.copyfile(CONFIG / name, dest)
        os.chown(dest, 0, UID)
        dest.chmod(0o440)
    runtime = RUN / "uipath-runtime"
    runtime.mkdir(exist_ok=True)
    os.chown(runtime, UID, UID)
    runtime.chmod(0o700)
    lock = os.open(CONFIG, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX)
        with tempfile.TemporaryDirectory(dir=RUN) as work:
            backend = prepare_bundle("backend", hostname, Path(work))
            prepare_bundle("signing", hostname, Path(work))
    finally:
        os.close(lock)
    register_ca(backend / "ca.pem")
    os.umask(original_mask)
    os.execvp("setpriv", ["setpriv", f"--reuid={UID}", f"--regid={UID}", "--clear-groups",
                          "--no-new-privs", "--", *sys.argv[1:]])


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"UiPath ALB certificate initialization failed: {error}")
