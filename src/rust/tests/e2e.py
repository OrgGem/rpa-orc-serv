"""Exercise the three native services against a disposable UiPath 23.4 SQL schema."""

import argparse
import base64
from contextlib import ExitStack, contextmanager
from datetime import datetime, timezone
import hashlib
import http.client
import io
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
import zipfile

import sql_fixture


ROOT = Path(__file__).resolve().parents[1]
PARTITION = "00000000-0000-4000-8000-000000000011"
ACCOUNT = "00000000-0000-4000-8000-000000000012"
FOLDERS = ["00000000-0000-4000-8000-000000000021", "00000000-0000-4000-8000-000000000022"]
RELEASE = "00000000-0000-4000-8000-000000000031"
CLIENT = "port-test"
SECRET = "port-test-fixture-secret"
PUBLISHER = "port-catalog-publisher"
PUBLISHER_SECRET = "port-catalog-fixture-secret"


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def write_json(path, fields):
    path.write_text(json.dumps(fields), encoding="utf-8")
    return str(path)


def openssl_path():
    executable = shutil.which("openssl")
    if executable:
        return executable
    if os.name == "nt":
        git = Path(os.environ.get("ProgramFiles", "C:/Program Files")) / "Git"
        for candidate in (git / "usr/bin/openssl.exe", git / "mingw64/bin/openssl.exe"):
            if candidate.is_file():
                return str(candidate)
    raise RuntimeError("OpenSSL is required for ephemeral test certificates and a fresh JWT signing key.")


def prepare_keys(directory):
    openssl = openssl_path()

    def run(*args):
        proc = subprocess.run([openssl, *args], cwd=directory, capture_output=True, timeout=40)
        check(proc.returncode == 0, f"OpenSSL {args[0]} could not prepare the test keys.")

    run("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-sha256",
        "-subj", "/CN=Rust Port Test CA", "-keyout", "ca.key", "-out", "ca.pem",
        "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    run("req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost", "-keyout", "tls.key", "-out", "tls.csr")
    (directory / "tls.ext").write_text("basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n", encoding="ascii")
    run("x509", "-req", "-in", "tls.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial",
        "-out", "tls.pem", "-days", "2", "-sha256", "-extfile", "tls.ext")
    run("genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048", "-out", "signing.pem")


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, fp, code, message, headers, new_url):
        return None


class _Ipv4LocalhostConnection(http.client.HTTPSConnection):
    def connect(self):
        if self.host == "localhost":
            self.sock = socket.create_connection(("127.0.0.1", self.port), self.timeout, self.source_address)
            self.sock = self._context.wrap_socket(self.sock, server_hostname=self.host)
        else:
            super().connect()


class _Ipv4HTTPSHandler(urllib.request.HTTPSHandler):
    def https_open(self, req):
        return self.do_open(_Ipv4LocalhostConnection, req, context=self._context)


class Http:
    def __init__(self, ca):
        tls = ssl.create_default_context(cafile=str(ca))
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect(),
                                                   _Ipv4HTTPSHandler(context=tls))

    def request(self, url, *, method="GET", headers=None, body=None, raw_body=None, form=None, status=200, expect_bytes=False):
        request_headers = dict(headers or {})
        data = None
        if raw_body is not None:
            data = raw_body
        elif body is not None:
            data = json.dumps(body).encode()
            request_headers.setdefault("Content-Type", "application/json")
        if form is not None:
            data = urllib.parse.urlencode(form).encode()
            request_headers["Content-Type"] = "application/x-www-form-urlencoded"
        request = urllib.request.Request(url, data=data, headers=request_headers, method=method)
        try:
            response = self.opener.open(request, timeout=8)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            raw = response.read()
            # Only the path and status are safe diagnostic output for token requests.
            if response.status != status:
                public_reason = ""
                try:
                    failure = json.loads(raw)
                    if isinstance(failure, dict) and failure.get("message") in ("Database unavailable.", "Identity metadata unavailable."):
                        public_reason = " " + failure["message"]
                    elif isinstance(failure, dict) and failure.get("error"):
                        public_reason = " error=" + str(failure["error"])
                except (ValueError, UnicodeError):
                    pass
                raise RuntimeError(f"{method} {urllib.parse.urlsplit(url).path}: expected HTTP {status}, got {response.status}.{public_reason}")
            if not raw:
                return None
            if expect_bytes:
                return raw
            if "json" in response.headers.get("Content-Type", "").lower():
                return json.loads(raw)
            return raw.decode("utf-8")

    def raw_open(self, url, *, method="GET", headers=None, data=None, form=None):
        request_headers = dict(headers or {})
        if form is not None:
            data = urllib.parse.urlencode(form).encode()
            request_headers["Content-Type"] = "application/x-www-form-urlencoded"
        request = urllib.request.Request(url, data=data, headers=request_headers, method=method)
        try:
            response = self.opener.open(request, timeout=8)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            return response.status, {k.lower(): v for k, v in response.headers.items()}, response.read()

    def token(self, issuer, client_id, secret, scopes, *, status=200):
        return self.request(issuer + "/connect/token", method="POST", status=status,
                            form={"grant_type": "client_credentials", "client_id": client_id,
                                  "client_secret": secret, "scope": scopes})

    def introspect(self, url, token, secret="port-introspect-orchestrator-fixture", *, status=200):
        return self.request(url, method="POST", status=status,
                            form={"token": token, "client_id": "UiPath.Orchestrator", "client_secret": secret})


def build_binaries(bin_dir):
    if bin_dir is None:
        subprocess.run(["cargo", "build", "--workspace", "--bins", "--locked"], cwd=ROOT, check=True)
        metadata = subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version=1"], cwd=ROOT)
        bin_dir = Path(json.loads(metadata)["target_directory"]) / "debug"
    names = ("uipath-identity", "uipath-resource-catalog", "uipath-orchestrator")
    binaries = [bin_dir.resolve() / (name + (".exe" if os.name == "nt" else "")) for name in names]
    for binary in binaries:
        check(binary.is_file(), f"Missing binary {binary}")
    return binaries


def seed_fixture(config):
    marker = sql_fixture.sql(config["container"], config["database"],
                             "SELECT CONVERT(nvarchar(64),value) FROM sys.extended_properties WHERE class=0 AND name=N'RustPortTestOwner';")
    check(config["database"].startswith("Rust234Test_") and marker == config["marker"], "Expected a marked disposable SQL fixture.")
    for seed in ("crates/orchestrator-core/tests/seed-23.4.sql", "app/src/queues/seed-23.4.sql",
                 "crates/orchestrator-identity/tests/fixture_23_4.sql", "tests/folder-access-23.4.sql"):
        sql_fixture.sql(config["container"], config["database"], (ROOT / seed).read_text(encoding="utf-8"))


@contextmanager
def database(args, temp):
    owned = args.fixture is None
    directory = args.fixture or temp / "sql"
    if owned:
        sql_fixture.create(directory, args.source, args.container, args.sql_port)
    try:
        config = sql_fixture.load(directory)
        seed_fixture(config)
        yield config
    finally:
        if owned:
            sql_fixture.remove(directory)


def run_rust_tests(fixture, temp, port, *, ignored_only=False):
    # Exercise resx access separately from Orchestrator role lookup.
    catalog_dir = temp / "catalog-sql"
    sql_fixture.create(catalog_dir, fixture["source"], fixture["container"], port)
    try:
        catalog = sql_fixture.load(catalog_dir)
        env = {**os.environ, "ORCHESTRATOR_TEST_SQL": fixture["connection"],
               "UIPATH_RUST_IDENTITY_TEST_SQL": fixture["connection"],
               "CATALOG_TEST_DB": catalog["connection"], "CATALOG_TEST_ORCHESTRATOR_DB": fixture["connection"]}
        selection = "--ignored" if ignored_only else "--include-ignored"
        subprocess.run(["cargo", "test", "--workspace", "--locked", "--", selection, "--test-threads=1"],
                       cwd=ROOT, env=env, check=True)
    finally:
        sql_fixture.remove(catalog_dir)


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def start(stack, directory, binary, args, env, reservation=None):
    if reservation is not None:
        reservation.close()
    with open(directory / f"{binary.stem}.log", "a", encoding="utf-8") as log:
        proc = subprocess.Popen([str(binary), *args], cwd=directory, env=env,
                                stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
    stack.callback(stop, proc)
    return proc


def ready(http, process, name, url):
    end = time.monotonic() + 30
    while time.monotonic() < end:
        check(process.poll() is None, f"{name} exited before readiness (exit {process.returncode}).")
        try:
            return http.request(url)
        except (urllib.error.URLError, ConnectionError, TimeoutError, RuntimeError):
            time.sleep(0.15)
    raise RuntimeError(f"{name} did not become ready at {urllib.parse.urlsplit(url).path}.")


def exercise_jobs(http, app, headers, run_id, *, strict_stop=True):
    denied = http.request(app + "/odata/Jobs", status=401)
    check(denied["unAuthorizedRequest"] is True, "Missing bearer must produce Orchestrator's 401 envelope.")
    denied = http.request(app + "/odata/Jobs/UiPath.Server.Configuration.OData.StartJobs", method="POST", status=401)
    check(denied["unAuthorizedRequest"] is True, "Job mutations must authenticate the caller before reading the body.")
    lookup = "/odata/Releases?" + urllib.parse.urlencode({"$filter": "Name eq 'Rust test process'",
        "$select": "Id,Key,Name,ProcessKey,ProcessVersion", "$count": "true"})
    releases = http.request(app + lookup, headers=headers)
    matches = [row for row in releases["value"] if row["Key"].lower() == RELEASE]
    check(len(matches) == 1 and matches[0]["ProcessKey"] == "Rust.Test.Package", "The expected released process was not visible in its folder.")
    detail = http.request(app + f"/odata/Releases({matches[0]['Id']})?$select=Key,ProcessVersion", headers=headers)
    check(detail["Key"] == matches[0]["Key"] and detail["ProcessVersion"] == "1.0.0", "Release lookup did not match the installed package version.")
    other = http.request(app + lookup, headers={**headers, "X-UIPATH-OrganizationUnitId": "2"})
    check(all(row["Key"].lower() != RELEASE for row in other["value"]), "The release leaked across the folder boundary.")
    result = http.request(app + "/odata/Jobs/UiPath.Server.Configuration.OData.StartJobs", method="POST", headers=headers,
                          body={"startInfo": {"ReleaseKey": detail["Key"], "Strategy": "ModernJobsCount", "JobsCount": 1, "Reference": run_id}}, status=201)
    check(len(result["value"]) == 1, "StartJobs did not return one job.")
    job = result["value"][0]
    check(job["State"] == "Pending", "Started job state is not Pending.")
    path = app + f"/odata/Jobs({job['Id']})"
    check(http.request(path + "?$select=Id,State,Key", headers=headers)["Key"] == job["Key"], "Persisted job key changed.")
    selected = http.request(app + "/odata/Jobs?$select=Id,State&$top=1&$count=true", headers=headers)
    check(selected["@odata.count"] >= 1 and selected["value"], "Jobs listing did not reach the backed collection.")
    if strict_stop:
        http.request(path + "/UiPath.Server.Configuration.OData.StopJob", method="POST", headers=headers, body={"strategy": "SoftStop"})
        check(http.request(path, headers=headers)["State"] == "Stopped", "StopJob did not persist its transition.")
    else:
        st, _, _ = http.raw_open(
            path + "/UiPath.Server.Configuration.OData.StopJob",
            method="POST",
            headers={**headers, "Content-Type": "application/json"},
            data=json.dumps({"strategy": "SoftStop"}).encode(),
        )
        check(st in (200, 409), f"Unexpected StopJob status: {st}")
        cur = http.request(path, headers=headers)
        check(
            cur["State"] == "Stopped"
            or (cur["State"] in ("Stopping", "Terminating", "Faulted", "Successful") and bool(cur.get("HostMachineName"))),
            f"StopJob did not persist its transition: {cur}",
        )


def provision_folders(http, catalog, token):
    headers = {"Authorization": "Bearer " + token, "Content-Type": "application/cloudevents+json"}
    for n, (key, name) in enumerate(zip(FOLDERS, ("Shared", "Other")), 1):
        event = {"specversion": "1.0", "id": "rust-e2e-folder-" + key, "source": "/orchestrator",
                 "type": "com.uipath.orchestrator.folder.created", "time": "2026-01-01T00:00:00Z",
                 "tenantid": PARTITION, "data": {"key": key, "displayName": name, "fullyQualifiedName": name,
                 "code": f"{n:05d}", "accountKey": ACCOUNT, "type": "Standard"}}
        for _ in range(2):
            http.request(catalog + "/api/messagebus", method="POST", headers=headers, body=event)


def exercise_queues(http, app, headers, run_id):
    query = urllib.parse.urlencode({"$filter": "Name eq 'RustNativeQueue'", "$select": "Id,Key,Name,EnforceUniqueReference"})
    definitions = http.request(app + "/odata/QueueDefinitions?" + query, headers=headers)["value"]
    check(len(definitions) == 1 and definitions[0]["EnforceUniqueReference"], "Expected exactly the seeded unique-reference queue.")
    queue = definitions[0]
    detail = http.request(app + f"/odata/QueueDefinitions({queue['Id']})?$select=Key", headers=headers)
    check(detail["Key"] == queue["Key"], "Queue definition lookup changed its key.")
    add = app + "/odata/Queues/UiPathODataSvc.AddQueueItem"
    data = {"itemData": {"Name": queue["Name"], "Priority": "Normal", "Reference": run_id, "SpecificContent": {"Code": "A"}}}
    item = http.request(add, method="POST", headers=headers, body=data, status=201)
    check(item["Status"] == "New" and item["Priority"] == "Normal" and item["QueueDefinitionId"] == queue["Id"],
          "Queue transaction was not admitted to the selected queue.")
    item_url = app + f"/odata/QueueItems({item['Id']})"
    stored = http.request(item_url, headers=headers)
    check(stored["Key"] == item["Key"] and stored["Reference"] == run_id and stored["SpecificContent"] == {"Code": "A"},
          "Queue transaction payload did not survive a read from SQL.")
    duplicate = http.request(add, method="POST", headers=headers, body=data, status=409)
    check(duplicate["errorCode"] == 1016, "Duplicate queue reference returned an unexpected error.")
    reference = urllib.parse.urlencode({"$filter": f"Reference eq '{run_id}'", "$select": "Id,Reference", "$count": "true"})
    listed = http.request(app + "/odata/QueueItems?" + reference, headers=headers)
    check(listed["@odata.count"] == 1 and listed["value"] == [{"Id": item["Id"], "Reference": run_id}],
          "Queue collection did not return a single committed transaction.")
    other = {**headers, "X-UIPATH-OrganizationUnitId": "2"}
    http.request(item_url, headers=other, status=404)
    http.request(add, method="POST", headers=other, body=data, status=404)


def exercise_assets(http, app, catalog, bearer, run_id, recover_delivery):
    headers = {**bearer, "X-UIPATH-OrganizationUnitId": "1"}
    asset = http.request(app + "/odata/Assets", method="POST", headers=headers, status=201,
                         body={"Name": run_id, "ValueScope": "Global", "ValueType": "Text", "StringValue": "E2E text", "HasDefaultValue": True})
    check(asset["Name"] == run_id and uuid.UUID(asset["Key"]).int, "Asset creation did not return its persisted name and key.")
    entity_key = asset["Key"].lower()
    recover_delivery(entity_key)
    catalog_auth = {**bearer, "X-UiPath-Internal-AccountId": ACCOUNT, "X-UiPath-Internal-TenantId": PARTITION}
    url = catalog + "/Entities/Asset?" + urllib.parse.urlencode({"skip": 0, "take": 100, "name": run_id})

    def read(folder):
        page = http.request(url, headers={**catalog_auth, "X-UIPATH-FolderKey": folder})
        return [row for row in page["value"] if row["entityKey"].lower() == entity_key]

    def wait_visible(folder, present=True, description=None):
        until = time.monotonic() + 35
        while time.monotonic() < until:
            matches = read(folder)
            if not present and not matches:
                return
            if present and matches and (description is None or matches[0].get("description") == description):
                check(len(matches) == 1 and matches[0]["name"] == run_id and matches[0]["entityType"] == "Asset", "Catalog returned a different entity.")
                check(folder in {item["key"].lower() for item in matches[0]["folders"]}, "Catalog returned an asset without its requested folder link.")
                return
            time.sleep(0.15)
        raise RuntimeError(f"Resource Catalog did not reach expected asset visibility ({present}) in folder {folder}.")

    wait_visible(FOLDERS[0])
    check(not read(FOLDERS[1]), "Second folder saw the asset before sharing.")
    http.request(app + "/odata/Assets/UiPath.Server.Configuration.OData.ShareToFolders", method="POST", headers=headers,
                 body={"AssetIds": [asset["Id"]], "ToAddFolderIds": [2], "ToRemoveFolderIds": []}, status=204)
    wait_visible(FOLDERS[1])
    shared = http.request(app + f"/odata/Assets({asset['Id']})", headers={**bearer, "X-UIPATH-OrganizationUnitId": "2"})
    check(shared["Key"].lower() == entity_key, "Shared folder read a different Orchestrator asset.")
    asset_path = app + f"/odata/Assets({asset['Id']})"
    http.request(asset_path, method="PUT", headers=headers,
                 body={"Name": run_id, "Description": "Updated through Orchestrator", "ValueScope": "Global", "ValueType": "Text", "StringValue": "Updated text", "HasDefaultValue": True})
    updated = http.request(asset_path, headers={**bearer, "X-UIPATH-OrganizationUnitId": "2"})
    check(updated["StringValue"] == "Updated text", "Shared asset did not reflect the updated SQL-backed value.")
    wait_visible(FOLDERS[1], description="Updated through Orchestrator")
    folder_route = app + f"/odata/Assets/UiPath.Server.Configuration.OData.GetFoldersForAsset(id={asset['Id']})"
    listed = http.request(folder_route, headers=headers)
    check(listed["TotalFoldersCount"] == 2 and {row["Id"] for row in listed["AccessibleFolders"]} == {1, 2},
          "GetFoldersForAsset did not return both linked folders.")
    http.request(app + "/odata/Assets/UiPath.Server.Configuration.OData.ShareToFolders", method="POST", headers=headers,
                 body={"AssetIds": [asset["Id"]], "ToAddFolderIds": [], "ToRemoveFolderIds": [2]}, status=204)
    wait_visible(FOLDERS[1], present=False)
    wait_visible(FOLDERS[0])
    http.request(asset_path, method="DELETE", headers=headers, status=204)
    http.request(asset_path, headers=headers, status=404)
    wait_visible(FOLDERS[0], present=False)


class SignalRWebSocket:
    """Minimal stdlib RFC 6455 TLS WebSocket client for SignalR JSON Hub Protocol v1."""

    def __init__(self, ca, url, headers=None):
        parsed = urllib.parse.urlsplit(url)
        host = parsed.hostname
        port = parsed.port or 443
        path = parsed.path + (f"?{parsed.query}" if parsed.query else "")
        raw_sock = socket.create_connection(("127.0.0.1" if host == "localhost" else host, port), timeout=10)
        ctx = ssl.create_default_context(cafile=str(ca))
        self.sock = ctx.wrap_socket(raw_sock, server_hostname=host)
        self.sock.settimeout(10)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        lines = [
            f"GET {path} HTTP/1.1",
            f"Host: {host}:{port}",
            "Upgrade: websocket",
            "Connection: Upgrade",
            f"Sec-WebSocket-Key: {key}",
            "Sec-WebSocket-Version: 13",
        ]
        for k, v in (headers or {}).items():
            lines.append(f"{k}: {v}")
        self.sock.sendall(("\r\n".join(lines) + "\r\n\r\n").encode("utf-8"))
        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = self.sock.recv(4096)
            check(chunk, "WebSocket handshake closed prematurely.")
            buf += chunk
        head, self.extra = buf.split(b"\r\n\r\n", 1)
        status_line = head.split(b"\r\n", 1)[0].decode("ascii", "replace")
        check("101" in status_line, f"Expected WebSocket 101 Switching Protocols, got: {status_line}")

    def _read_exact(self, n):
        while len(self.extra) < n:
            chunk = self.sock.recv(4096)
            check(chunk, "WebSocket connection closed unexpectedly.")
            self.extra += chunk
        out, self.extra = self.extra[:n], self.extra[n:]
        return out

    def send_text(self, text):
        payload = text.encode("utf-8")
        mask = os.urandom(4)
        header = bytearray([0x81])
        ln = len(payload)
        if ln < 126:
            header.append(0x80 | ln)
        elif ln < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack("!H", ln))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack("!Q", ln))
        header.extend(mask)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        self.sock.sendall(bytes(header) + masked)

    def recv_text(self):
        while True:
            b1, b2 = self._read_exact(2)
            opcode = b1 & 0x0F
            ln = b2 & 0x7F
            if ln == 126:
                ln = struct.unpack("!H", self._read_exact(2))[0]
            elif ln == 127:
                ln = struct.unpack("!Q", self._read_exact(8))[0]
            if b2 & 0x80:
                mask = self._read_exact(4)
                raw = self._read_exact(ln)
                data = bytes(b ^ mask[i % 4] for i, b in enumerate(raw))
            else:
                data = self._read_exact(ln)
            if opcode == 0x8:
                raise RuntimeError("WebSocket closed by server.")
            if opcode == 0x9:  # ping -> pong
                continue
            if opcode == 0x1:
                return data.decode("utf-8")

    def recv_notification(self):
        while True:
            for raw in self.recv_text().split("\x1e"):
                raw = raw.strip()
                if not raw:
                    continue
                frame = json.loads(raw)
                if frame.get("type") == 6:
                    continue
                return frame

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass


def provision_background_robot(fixture, machine_id, folder_id=1):
    batch = (ROOT / "tests/background-robot-23.4.sql").read_text(encoding="utf-8-sig")
    sql_fixture.sql(fixture["container"], fixture["database"],
                    f"DECLARE @machine bigint={int(machine_id)}, @folder bigint={int(folder_id)};\n" + batch)


def exercise_robot_machine(http, app, issuer, ca, bearer, fixture, run_id):
    headers = {**bearer, "X-UIPATH-OrganizationUnitId": "1"}
    # 1. Verify RobotsService and SignalR auth error parity with UiPath 23.4.0.
    missing_key = http.request(app + "/api/RobotsService/StartService", method="POST", body={}, status=400)
    check(missing_key["errorCode"] == 1000, "Missing X-ROBOT-LICENSE must return errorCode 1000.")
    invalid_key = http.request(app + "/api/RobotsService/StartService", method="POST",
                               headers={"X-ROBOT-LICENSE": "00000000-0000-0000-0000-000000000000"},
                               body={}, status=400)
    check(invalid_key["errorCode"] == 1203, "Unknown X-ROBOT-LICENSE must return errorCode 1203.")
    http.request(app + "/signalr/robots/negotiate?negotiateVersion=1", method="POST", body={}, status=401)

    # 2. Create a Template machine and assign it to Folder 1.
    machine_name = "RustWorker-" + run_id[-8:]
    machine = http.request(app + "/odata/Machines", method="POST", headers=bearer, status=201,
                           body={"Name": machine_name, "Description": "E2E worker template",
                                 "Type": "Template", "Scope": "Default", "UnattendedSlots": 2})
    check(machine["Name"] == machine_name and machine["UnattendedSlots"] == 2
          and uuid.UUID(machine["Key"]).int and bool(machine.get("ClientSecret")),
          "Machine creation did not persist expected fields or return ClientSecret.")
    dup = http.request(app + "/odata/Machines", method="POST", headers=bearer, status=409,
                       body={"Name": machine_name, "Type": "Template", "UnattendedSlots": 1})
    check(dup["errorCode"] == 1001, "Duplicate machine name must return errorCode 1001.")
    http.request(app + f"/odata/Machines({machine['Id']})", method="PUT", headers=bearer,
                 body={"Name": machine_name, "Description": "Updated worker", "UnattendedSlots": 2})
    fetched = http.request(app + f"/odata/Machines({machine['Id']})?$select=Id,Name,Description,LicenseKey", headers=bearer)
    check(fetched["Description"] == "Updated worker", "Machine update did not persist.")
    http.request(app + "/odata/Folders/UiPath.Server.Configuration.OData.AssignMachines", method="POST",
                 headers=bearer, body={"assignments": {"MachineIds": [machine["Id"]], "FolderIds": [1]}})
    assigned = http.request(app + "/odata/Machines/UiPath.Server.Configuration.OData.GetAssignedMachines(folderId=1)",
                            headers=bearer)
    check(any(m["Id"] == machine["Id"] for m in assigned["value"]), "Assigned machine not visible in folder.")

    provision_background_robot(fixture, machine["Id"])

    # 3. Connect simulated Robot via Machine Key + SignalR WebSocket.
    host_name = "WIN-ROBOT-E2E"
    robot_headers = {
        "X-ROBOT-LICENSE": machine["LicenseKey"],
        "X-ROBOT-MACHINE-ENCODED": base64.b64encode(host_name.encode("utf-8")).decode("ascii"),
        "X-ROBOT-SERVICE-USERNAME-ENCODED": base64.b64encode(b"CORP\\robot-svc").decode("ascii"),
        "X-ROBOT-VERSION": "23.4.0",
        "X-ROBOT-AGENT": "UiPath.Robot/23.4.0 (Windows NT 10)",
    }
    settings_url = app + "/odata/Settings/UiPath.Server.Configuration.OData.GetServicesSettings"
    http.request(settings_url, status=400)
    response = http.request(settings_url, headers=robot_headers)
    settings = dict(zip(response["Keys"], response["Values"], strict=True))
    check(settings["MonitoringUrl"].rstrip("/") == app and settings["TenantKey"].lower() == PARTITION,
          "Robot settings did not identify the current deployment and the machine's partition.")
    check({feed["PackagePurpose"] for feed in json.loads(settings["Deployment.Nuget.Feeds"])}
          == {"Processes", "Libraries"}, "Expected both local tenant feeds.")
    neg = http.request(app + "/signalr/robots/negotiate?negotiateVersion=1", method="POST",
                       headers=robot_headers, body={})
    check(neg.get("negotiateVersion") == 1 and neg.get("connectionToken"),
          "SignalR negotiate did not return a connectionToken.")
    ws_url = app + "/signalr/robots?id=" + urllib.parse.quote(neg["connectionToken"])
    ws = SignalRWebSocket(ca, ws_url, headers=robot_headers)
    try:
        ws.send_text('{"protocol":"json","version":1}\x1e')
        handshake = ws.recv_text()
        check(handshake == "{}\x1e", f"Unexpected SignalR handshake reply: {handshake!r}")
        ws.send_text('{"type":6}\x1e')
        check(ws.recv_text() == '{"type":6}\x1e', "SignalR ping did not echo.")
        ws.send_text('{"type":1,"invocationId":"sub-1","target":"Subscribe","arguments":["custom-group"]}\x1e')
        sub_reply = json.loads(ws.recv_text().rstrip("\x1e"))
        check(sub_reply.get("type") == 3 and sub_reply.get("invocationId") == "sub-1" and "error" not in sub_reply,
              "RobotHub Subscribe invocation failed.")

        # 4. StartService + GetProcesses + Sessions OData + Stats.
        started_svc = http.request(app + "/api/RobotsService/StartService", method="POST",
                                   headers=robot_headers, body={"serviceUserName": "CORP\\robot-svc"})
        check(started_svc["isUnattended"] is True and started_svc["isUnattendedLicensed"] is True,
              "StartService did not reflect machine unattended capacity.")
        processes = http.request(app + "/api/RobotsService/GetProcesses", headers=robot_headers)
        check(any(p["PackageId"] == "Rust.Test.Package" and p["PackageVersion"] == "1.0.0" for p in processes),
              "GetProcesses did not expose the assigned folder's release.")
        sessions = http.request(app + f"/odata/Sessions/UiPath.Server.Configuration.OData.GetMachineSessions(key={machine['Id']})",
                                headers=bearer)
        check(len(sessions["value"]) == 1 and sessions["value"][0]["State"] == "Available"
              and sessions["value"][0]["HostMachineName"] == host_name,
              "StartService did not register an Available machine session in dbo.Sessions.")
        runtimes = http.request(app + "/odata/Sessions/UiPath.Server.Configuration.OData.GetMachineSessionRuntimesByFolderId(folderId=1)",
                                headers=bearer)
        check(any(r["MachineId"] == machine["Id"] and r["Runtimes"] == 2 for r in runtimes["value"]),
              "MachineSessionRuntimes did not report machine slots.")
        sess_stats = {row["title"]: row["count"] for row in http.request(app + "/api/Stats/GetSessionsStats", headers=bearer)}
        check(sess_stats["Available"] >= 1, "GetSessionsStats did not count the connected machine session.")

        # 5. StartJobs triggers real-time SignalR push -> Robot claims via HeartbeatV2 -> Running -> Successful.
        started = http.request(app + "/odata/Jobs/UiPath.Server.Configuration.OData.StartJobs", method="POST",
                               headers=headers,
                               body={"startInfo": {"ReleaseKey": RELEASE, "Strategy": "ModernJobsCount",
                                                   "JobsCount": 1, "Reference": run_id + "-robot"}}, status=201)
        job = started["value"][0]
        peer = http.request(app + "/odata/Machines", method="POST", headers=bearer, status=201,
                            body={"Name": machine_name + "-peer", "Type": "Template", "UnattendedSlots": 1})
        http.request(app + "/odata/Folders/UiPath.Server.Configuration.OData.AssignMachines", method="POST",
                     headers=bearer, body={"assignments": {"MachineIds": [peer["Id"]], "FolderIds": [1]}})
        peer_headers = {**robot_headers, "X-ROBOT-LICENSE": peer["LicenseKey"]}

        def job_snapshot():
            return sql_fixture.sql(fixture["container"], fixture["database"], f"""
                SELECT j.State,j.MachineId,j.HostMachineName,j.Info,j.OutputArguments,j.StartTime,j.EndTime,
                       (SELECT COUNT(*) FROM dbo.JobEvents e WHERE e.JobId=j.Id) AS Events
                FROM dbo.Jobs j WHERE j.Id={int(job["Id"])} FOR JSON PATH, INCLUDE_NULL_VALUES;""")

        def verify_report_denied(sender):
            before = job_snapshot()
            http.request(app + "/api/RobotsService/SubmitJobState", method="POST", status=404, headers=sender,
                         body=[{"jobKey": job["Key"], "jobState": "Successful", "info": "fixture report",
                                "outputArguments": '{"result":"fixture"}'}])
            check(job_snapshot() == before, "Denied state report changed the job or its audit events.")

        verify_report_denied(robot_headers)  # A job must be claimed before its state can be reported.
        notif = ws.recv_notification()
        check(notif.get("type") == 1 and notif.get("target") == machine["LicenseKey"],
              "Expected a notification addressed to the authenticated machine.")
        notif_body = json.loads(notif["arguments"][0])
        check(notif_body.get("type") == 3, f"Unexpected notification payload: {notif_body}")

        hb = http.request(app + "/api/robotsservice/HeartbeatV2", method="POST", headers=robot_headers,
                          body={"heartbeats": [], "commandState": "All"})
        check(hb["serviceSettingsStamp"] == settings["ServiceSettingsStamp"], "Heartbeat settings stamp changed.")
        cmds = hb["commands"]
        check(len(cmds) == 1 and uuid.UUID(cmds[0]["robotKey"]).int and cmds[0]["data"]["type"] == "StartProcess"
              and cmds[0]["data"]["jobKey"].lower() == job["Key"].lower()
              and cmds[0]["data"]["packageId"] == "Rust.Test.Package",
              f"HeartbeatV2 did not dispatch the pending job: {hb}")

        verify_report_denied(peer_headers)
        before = job_snapshot()
        http.request(app + "/api/robotsservice/HeartbeatV2", method="POST", headers=peer_headers,
                     body={"heartbeats": [{"jobKey": job["Key"], "jobState": "Successful"}],
                           "commandState": "Canceling"})
        check(job_snapshot() == before, "Heartbeat from another machine changed the claimed job.")
        verify_report_denied({**robot_headers, "X-ROBOT-MACHINE-ENCODED": base64.b64encode(b"OTHER-HOST").decode()})
        http.request(app + f"/odata/Machines({peer['Id']})", method="DELETE", headers=bearer, status=204)
        http.request(app + "/api/RobotsService/SubmitJobState", method="POST", headers=robot_headers,
                     body=[{"jobKey": job["Key"], "jobState": "Running", "robotState": "Busy",
                            "info": "Executing workflow"}])
        running = http.request(app + f"/odata/Jobs({job['Id']})", headers=headers)
        check(running["State"] == "Running" and running["HostMachineName"] == host_name and running["StartTime"] is not None,
              "SubmitJobState(Running) did not update dbo.Jobs.")

        http.request(app + "/api/RobotsService/SubmitJobState", method="POST", headers=robot_headers,
                     body=[{"jobKey": job["Key"], "jobState": "Successful", "robotState": "Available",
                            "outputArguments": '{"result":"ok"}', "info": "Done"}])
        done = http.request(app + f"/odata/Jobs({job['Id']})", headers=headers)
        check(done["State"] == "Successful" and done["EndTime"] is not None
              and done["OutputArguments"] == '{"result":"ok"}',
              "SubmitJobState(Successful) did not persist completion and output.")

        # 6. StopJob triggers SignalR StopJob push -> HeartbeatV2 returns StopProcess -> StopService disconnects cleanly.
        job2 = http.request(app + "/odata/Jobs/UiPath.Server.Configuration.OData.StartJobs", method="POST",
                            headers=headers,
                            body={"startInfo": {"ReleaseKey": RELEASE, "Strategy": "ModernJobsCount",
                                                "JobsCount": 1, "Reference": run_id + "-stop"}}, status=201)["value"][0]
        _ = ws.recv_notification()  # StartJob push
        hb2 = http.request(app + "/api/RobotsService/HeartbeatV2", method="POST", headers=robot_headers,
                           body={"heartbeats": [], "commandState": "All"})
        check(len(hb2["commands"]) == 1 and hb2["commands"][0]["data"]["jobKey"].lower() == job2["Key"].lower(),
              "Second job was not claimed by robot.")
        http.request(app + "/api/RobotsService/SubmitJobState", method="POST", headers=robot_headers,
                     body=[{"jobKey": job2["Key"], "jobState": "Running", "robotState": "Busy"}])
        http.request(app + f"/odata/Jobs({job2['Id']})/UiPath.Server.Configuration.OData.StopJob", method="POST",
                     headers=headers, body={"strategy": "SoftStop"})
        stop_push = ws.recv_notification()
        check(stop_push.get("type") == 1 and stop_push.get("target") == machine["LicenseKey"]
              and json.loads(stop_push["arguments"][0]).get("type") == 3,
              "StopJob did not wake the authenticated machine.")
        hb_cancel = http.request(app + "/api/RobotsService/HeartbeatV2", method="POST", headers=robot_headers,
                                 body={"heartbeats": [], "commandState": "Canceling"})
        check(len(hb_cancel["commands"]) == 1 and hb_cancel["commands"][0]["data"]["type"] == "StopProcess"
              and hb_cancel["commands"][0]["data"]["stopStrategy"] == "SoftStop",
              f"HeartbeatV2(Canceling) did not return StopProcess command: {hb_cancel}")

        http.request(app + "/api/RobotsService/StopService", method="POST", headers=robot_headers,
                     body={"heartbeats": []}, status=204)
        after_stop = http.request(app + f"/odata/Jobs({job2['Id']})", headers=headers)
        check(after_stop["State"] == "Stopped", "StopService did not finalize stopping job as Stopped.")
        sess_after = http.request(app + f"/odata/Sessions/UiPath.Server.Configuration.OData.GetMachineSessions(key={machine['Id']})",
                                  headers=bearer)
        check(sess_after["value"][0]["State"] == "Disconnected", "StopService did not transition session to Disconnected.")
    finally:
        ws.close()

    # 7. Auto-provisioned Machine OAuth Client Credentials + secret rotation + unresponsive session sweep.
    machine_client_id = machine["Key"]
    initial_secret = machine["ClientSecret"]
    machine_token = http.token(issuer, machine_client_id, initial_secret, "OR.Robots.Read")["access_token"]
    secrets_list = http.request(app + f"/api/clientsecrets/{machine_client_id}", headers=bearer)
    check(len(secrets_list) == 1 and secrets_list[0]["secret"].endswith("***"),
          f"Expected masked machine secret list, got: {secrets_list}")
    rotated = http.request(app + f"/api/clientsecrets/{machine_client_id}", method="POST", headers=bearer)
    rotated_secret = rotated["secret"]
    check(rotated_secret and rotated_secret != initial_secret, "Failed to generate rotated machine secret.")
    http.request(app + f"/api/clientsecrets/{secrets_list[0]['id']}", method="DELETE", headers=bearer, status=204)
    check(http.token(issuer, machine_client_id, initial_secret, "OR.Robots.Read", status=400) == {"error": "invalid_client"},
          "Deleted machine secret still accepted by Identity.")
    machine_token = http.token(issuer, machine_client_id, rotated_secret, "OR.Robots.Read")["access_token"]
    oauth_robot_headers = {
        "Authorization": "Bearer " + machine_token,
        "X-ROBOT-MACHINE-ENCODED": base64.b64encode(b"OAUTH-ROBOT-HOST").decode("ascii"),
        "X-ROBOT-VERSION": "23.4.0",
    }
    oauth_start = http.request(app + "/api/RobotsService/StartService", method="POST",
                               headers=oauth_robot_headers, body={})
    check(oauth_start["isUnattended"] is True, "Machine OAuth client-credentials StartService failed.")
    oauth_neg = http.request(app + "/signalr/robots/negotiate?negotiateVersion=1", method="POST",
                             headers=oauth_robot_headers, body={})
    check(oauth_neg.get("connectionToken"), "Machine OAuth client-credentials SignalR negotiate failed.")

    # Simulate abrupt heartbeat loss -> unresponsive sweep -> DeleteInactiveUnattendedSessions.
    sql_fixture.sql(fixture["container"], fixture["database"], f"""
        SET QUOTED_IDENTIFIER ON;
        UPDATE dbo.Sessions
        SET ReportingTime = DATEADD(minute, -5, GETUTCDATE())
        WHERE MachineId = {machine['Id']} AND IsDeleted = 0 AND State = 0;
    """)
    stale = http.request(app + f"/odata/Sessions/UiPath.Server.Configuration.OData.GetMachineSessions(key={machine['Id']})",
                         headers=bearer)
    check(any(s.get("IsUnresponsive") is True for s in stale["value"]),
          f"Expected stale session to be marked IsUnresponsive=true: {stale}")
    http.request(app + "/odata/Sessions/UiPath.Server.Configuration.OData.DeleteInactiveUnattendedSessions",
                 method="POST", headers=bearer, body={}, status=204)
    after_purge = http.request(app + f"/odata/Sessions/UiPath.Server.Configuration.OData.GetMachineSessions(key={machine['Id']})",
                               headers=bearer)
    check(len(after_purge["value"]) == 0,
          f"DeleteInactiveUnattendedSessions did not remove stale unattended session: {after_purge}")

    # 8. Unassign and soft-delete machine, verifying OAuth client revocation.
    http.request(app + "/odata/Folders(1)/UiPath.Server.Configuration.OData.RemoveMachinesFromFolder",
                 method="POST", headers=bearer, body={"machineIds": [machine["Id"]]})
    http.request(app + f"/odata/Machines({machine['Id']})", method="DELETE", headers=bearer, status=204)
    http.request(app + f"/odata/Machines({machine['Id']})", headers=bearer, status=404)
    check(http.token(issuer, machine_client_id, rotated_secret, "OR.Robots.Read", status=400) == {"error": "invalid_client"},
          "Deleted machine OAuth client remained enabled in Identity.")


def build_test_nupkg(pkg_id, version, deps_xml="", project_json=None):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        nuspec = (
            '<?xml version="1.0" encoding="utf-8"?>'
            '<package xmlns="http://schemas.microsoft.com/packaging/2013/05/nuspec.xsd">'
            "<metadata>"
            f"<id>{pkg_id}</id>"
            f"<version>{version}</version>"
            "<authors>Acme</authors>"
            "<description>E2E Priority 1 package</description>"
            f"{deps_xml}"
            "</metadata></package>"
        )
        zf.writestr(f"{pkg_id}.nuspec", nuspec)
        if project_json is not None:
            zf.writestr("content/project.json", json.dumps(project_json))
            zf.writestr("content/Main.xaml", "<Activity />")
    return buf.getvalue()


def multipart_file_body(filename, payload):
    boundary = "----uipath-e2e-" + uuid.uuid4().hex
    parts = (
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="file"; filename="{filename}"\r\n'
        "Content-Type: application/octet-stream\r\n\r\n"
    ).encode("utf-8") + payload + f"\r\n--{boundary}--\r\n".encode("utf-8")
    return parts, f"multipart/form-data; boundary={boundary}"


def assign_port_test_to_folder(http, app, bearer, folder_id):
    pt_user = next(u for u in http.request(app + "/odata/Users", headers=bearer)["value"] if u["UserName"] == "port-test")
    pt_role = next(r for r in http.request(app + "/odata/Roles", headers=bearer)["value"] if r["Name"] == "RustPortFolder")
    http.request(app + "/odata/Folders/UiPath.Server.Configuration.OData.AssignUsers",
                 method="POST", headers=bearer, status=204,
                 body={"assignments": {"UserIds": [pt_user["Id"]],
                                       "RolesPerFolder": [{"FolderId": folder_id, "RoleIds": [pt_role["Id"]]}]}})


def exercise_priority1_workflow(http, app, issuer, bearer, fixture, run_id):
    p1_folder = http.request(app + "/odata/Folders", method="POST", headers=bearer, status=201,
                             body={"DisplayName": "CleanCacheLab_" + run_id[-8:],
                                   "ProvisionType": "Modern", "PermissionModel": "InheritFromTenant"})
    fid = p1_folder["Id"]
    assign_port_test_to_folder(http, app, bearer, fid)
    headers = {**bearer, "X-UIPATH-OrganizationUnitId": str(fid)}
    # 1. Publish Library dependency + Process v1.0.0 and v1.1.0, and check PackageFeeds/OData.
    lib_pkg = build_test_nupkg("Acme.Activities", "1.0.0")
    raw_lib, ct_lib = multipart_file_body("Acme.Activities.1.0.0.nupkg", lib_pkg)
    up_lib = http.request(app + "/odata/Libraries/UiPath.Server.Configuration.OData.UploadPackage",
                          method="POST", headers={**bearer, "Content-Type": ct_lib}, raw_body=raw_lib)
    check(len(up_lib["value"]) == 1, f"Unexpected library upload response: {up_lib}")

    folder_feed = http.request(app + f"/api/PackageFeeds/GetFolderFeed?folderId={fid}", headers=bearer)
    index = http.request(app + f"/nuget/v3/{folder_feed}/index.json", headers=bearer)
    publish_url = next(r["@id"] for r in index["resources"] if r["@type"] == "PackagePublish/2.0.0")

    deps = '<dependencies><group targetFramework="net6.0-windows"><dependency id="Acme.Activities" version="[1.0.0, )" /></group></dependencies>'
    pjson = {"main": "Main.xaml", "targetFramework": "Windows", "projectType": "Process",
             "expressionLanguage": "VisualBasic", "entryPoints": [{"filePath": "Main.xaml", "uniqueId": str(uuid.uuid4()),
             "input": [{"name": "in_Msg", "type": "System.String"}], "output": [{"name": "out_Result", "type": "System.String"}]}]}
    for ver in ("1.0.0", "1.1.0"):
        proc_pkg = build_test_nupkg("Acme.CleanFlow", ver, deps, pjson)
        raw_p, ct_p = multipart_file_body(f"Acme.CleanFlow.{ver}.nupkg", proc_pkg)
        if ver == "1.0.0":
            http.request(app + "/odata/Processes/UiPath.Server.Configuration.OData.UploadPackage",
                         method="POST", headers={**headers, "Content-Type": ct_p}, raw_body=raw_p)
        else:
            published = proc_pkg
            http.request(publish_url, method="PUT", headers={**bearer, "Content-Type": ct_p},
                         raw_body=raw_p, status=201)
    duplicate = build_test_nupkg("Acme.CleanFlow", "1.1.0", deps, {**pjson, "main": "Different.xaml"})
    check(duplicate != published, "Duplicate fixture must have different package content.")
    http.request(publish_url, method="PUT", headers={**bearer, "Content-Type": "application/octet-stream"},
                 raw_body=duplicate, status=409)

    feeds = http.request(app + "/api/PackageFeeds/GetFeeds", headers=bearer)
    check(any(f["Id"] == folder_feed and f["Purpose"] == "Processes" for f in feeds),
          f"GetFeeds missing folder processes feed {folder_feed}: {feeds}")
    libs = http.request(app + "/odata/Libraries/UiPath.Server.Configuration.OData.GetVersions(packageId='Acme.Activities')", headers=bearer)
    check(len(libs["value"]) == 1 and libs["value"][0]["Version"] == "1.0.0", "Library GetVersions failed.")
    proc_vers = http.request(app + "/odata/Processes/UiPath.Server.Configuration.OData.GetProcessVersions(processId='Acme.CleanFlow')", headers=headers)
    check({p["Version"] for p in proc_vers["value"]} >= {"1.0.0", "1.1.0"}, "Process GetProcessVersions incomplete.")
    args = http.request(app + "/odata/Processes/UiPath.Server.Configuration.OData.GetArguments(key='Acme.CleanFlow:1.0.0')", headers=headers)
    check("in_Msg" in (args.get("Input") or ""), f"GetArguments missing input metadata: {args}")
    dl_proc = http.request(app + "/odata/Processes/UiPath.Server.Configuration.OData.DownloadPackage(key='Acme.CleanFlow:1.0.0')",
                           headers=headers, expect_bytes=True)
    check(zipfile.ZipFile(io.BytesIO(dl_proc)).testzip() is None, "Downloaded process .nupkg is invalid ZIP.")

    # 2. Releases CRUD + version upgrade + rollback.
    rel_name = "CleanFlow-" + run_id[-8:]
    rel = http.request(app + "/odata/Releases", method="POST", headers=headers, status=201,
                       body={"Name": rel_name, "ProcessKey": "Acme.CleanFlow", "ProcessVersion": "1.0.0",
                             "Description": "v1", "InputArguments": '{"in_Msg":"hello"}'})
    check(rel["ProcessVersion"] == "1.0.0" and rel["FeedId"] == folder_feed, f"Release create failed: {rel}")
    rel = http.request(app + f"/odata/Releases({rel['Id']})/UiPath.Server.Configuration.OData.UpdateToLatestPackageVersion",
                       method="POST", headers=headers, body={})
    check(rel["ProcessVersion"] == "1.1.0", f"UpdateToLatestPackageVersion failed: {rel}")
    rel = http.request(app + f"/odata/Releases({rel['Id']})/UiPath.Server.Configuration.OData.RollbackToPreviousReleaseVersion",
                       method="POST", headers=headers, body={})
    check(rel["ProcessVersion"] == "1.0.0", f"RollbackToPreviousReleaseVersion failed: {rel}")
    rel = http.request(app + f"/odata/Releases({rel['Id']})/UiPath.Server.Configuration.OData.UpdateToSpecificPackageVersion",
                       method="POST", headers=headers, body={"packageVersion": "1.1.0"})
    check(rel["ProcessVersion"] == "1.1.0", f"UpdateToSpecificPackageVersion failed: {rel}")
    defaults = {"in_Msg": "world", "settings": {"labels": ["xin chào", None], "enabled": True}}
    rel = http.request(app + f"/odata/Releases({rel['Id']})", method="PUT", headers=headers,
                       body={"Name": rel_name, "Description": "updated-desc", "InputArguments": json.dumps(defaults)})
    check(rel["Description"] == "updated-desc" and json.loads(rel["InputArguments"]) == defaults,
          "PUT Release lost its configured arguments.")
    overrides = {"in_Msg": "new", "extra": None}
    start = app + "/odata/Jobs/UiPath.Server.Configuration.OData.StartJobs"
    customized = http.request(start, method="POST", headers=headers, status=201, body={"startInfo": {
        "ReleaseKey": rel["Key"], "Strategy": "ModernJobsCount", "JobsCount": 1,
        "InputArguments": json.dumps(overrides)}})["value"][0]
    check(json.loads(customized["InputArguments"]) == {**defaults, **overrides},
          "StartJobs did not apply job overrides while retaining other release defaults.")
    http.request(app + f"/odata/Jobs({customized['Id']})/UiPath.Server.Configuration.OData.StopJob",
                 method="POST", headers=headers, body={"strategy": "SoftStop"})

    # 3. Clean-cache Robot workflow: Machine OAuth -> StartJobs -> HeartbeatV2 feeds -> NuGet v3 download.
    machine = http.request(app + "/odata/Machines", method="POST", headers=bearer, status=201,
                           body={"Name": "CleanCache-" + run_id[-8:], "Type": "Template", "Scope": "Default", "UnattendedSlots": 1})
    http.request(app + "/odata/Folders/UiPath.Server.Configuration.OData.AssignMachines", method="POST",
                 headers=bearer, body={"assignments": {"MachineIds": [machine["Id"]], "FolderIds": [fid]}})
    provision_background_robot(fixture, machine["Id"], fid)
    m_scopes = "OR.Robots.Read OR.Execution.Read OR.Queues.Read OR.Queues.Write OR.Assets.Read OR.Assets.Write OR.Monitoring.Write"
    m_token = http.token(issuer, machine["Key"], machine["ClientSecret"], m_scopes)["access_token"]
    m_bearer = {"Authorization": "Bearer " + m_token}
    m_folder_hdrs = {**m_bearer, "X-UIPATH-OrganizationUnitId": str(fid)}
    robot_hdrs = {**m_bearer, "X-ROBOT-MACHINE-ENCODED": base64.b64encode(b"CLEAN-CACHE-HOST").decode("ascii"),
                  "X-ROBOT-VERSION": "23.4.0"}
    http.request(app + "/api/RobotsService/StartService", method="POST", headers=robot_hdrs, body={"serviceUserName": "svc"})

    job = http.request(app + "/odata/Jobs/UiPath.Server.Configuration.OData.StartJobs", method="POST",
                       headers=headers, status=201,
                       body={"startInfo": {"ReleaseKey": rel["Key"], "Strategy": "ModernJobsCount", "JobsCount": 1}})["value"][0]
    hb = http.request(app + "/api/RobotsService/HeartbeatV2", method="POST", headers=robot_hdrs,
                      body={"heartbeats": [], "commandState": "All"})
    cmd = next(c for c in hb["commands"] if c["data"]["jobKey"].lower() == job["Key"].lower())
    cmd_data = cmd["data"]
    check(json.loads(job["InputArguments"]) == defaults and json.loads(cmd_data["inputArguments"]) == defaults,
          "The job or the command delivered to the Robot lost the release defaults.")
    feed_url = cmd_data["feedUrl"]
    act_feed_url = cmd["executionSettings"]["activitiesFeedUrl"]
    check(folder_feed in feed_url and act_feed_url != feed_url, f"Expected separate feedUrl and activitiesFeedUrl: {cmd_data}")

    # Fetch NuGet v3 service index + registration + .nupkg + .nuspec with Machine OAuth ONLY.
    idx = http.request(feed_url, headers=m_bearer)
    base_addr = next(r["@id"] for r in idx["resources"] if r["@type"].startswith("PackageBaseAddress")).rstrip("/")
    reg_base = next(r["@id"] for r in idx["resources"] if r["@type"].startswith("RegistrationsBaseUrl")).rstrip("/")
    vers = http.request(f"{base_addr}/acme.cleanflow/index.json", headers=m_bearer)
    check("1.1.0" in vers["versions"], f"NuGet flat-container index missing 1.1.0: {vers}")
    nupkg_bytes = http.request(f"{base_addr}/acme.cleanflow/1.1.0/acme.cleanflow.1.1.0.nupkg",
                               headers=m_bearer, expect_bytes=True)
    check(nupkg_bytes == published, "Duplicate publication changed the bytes downloaded by the Robot.")
    nuspec_xml = http.request(f"{base_addr}/acme.cleanflow/1.1.0/acme.cleanflow.nuspec", headers=m_bearer)
    check("<id>Acme.CleanFlow</id>" in nuspec_xml, "NuGet v3 .nuspec mismatch.")
    reg = http.request(f"{reg_base}/acme.cleanflow/index.json", headers=m_bearer)
    check(reg["count"] >= 1, f"NuGet registration failed: {reg}")

    act_idx = http.request(act_feed_url, headers=m_bearer)
    act_base = next(r["@id"] for r in act_idx["resources"] if r["@type"].startswith("PackageBaseAddress")).rstrip("/")
    dep_bytes = http.request(f"{act_base}/acme.activities/1.0.0/acme.activities.1.0.0.nupkg",
                             headers=m_bearer, expect_bytes=True)
    check(zipfile.ZipFile(io.BytesIO(dep_bytes)).testzip() is None, "NuGet v3 dependency .nupkg corrupt.")

    # 4. Runtime Asset + Queue auto-retry + RobotLogs using Machine OAuth token.
    asset_name = "Cfg_" + run_id[-8:]
    asset = http.request(app + "/odata/Assets", method="POST", headers=headers, status=201,
                         body={"Name": asset_name, "ValueScope": "Global", "ValueType": "Text", "StringValue": "cfg-ok"})
    ra1 = http.request(app + "/odata/Assets/UiPath.Server.Configuration.OData.GetRobotAssetByNameForRobotKey",
                       method="POST", headers=m_folder_hdrs,
                       body={"assetName": asset_name, "robotKey": machine["Key"]})
    ra2 = http.request(app + f"/odata/Assets/UiPath.Server.Configuration.OData.GetRobotAssetByRobotId(robotId=1,assetName='{asset_name}')",
                       headers=m_folder_hdrs)
    check(ra1["StringValue"] == "cfg-ok" and ra2["StringValue"] == "cfg-ok", "RobotAsset endpoints mismatch.")

    q_name = "RetryQ-" + run_id[-8:]
    qdef = http.request(app + "/odata/QueueDefinitions", method="POST", headers=headers, status=201,
                        body={"Name": q_name, "AcceptAutomaticallyRetry": True, "MaxNumberOfRetries": 1})
    item0 = http.request(app + "/odata/Queues/UiPathODataSvc.AddQueueItem", method="POST", headers=headers, status=201,
                         body={"itemData": {"Name": q_name, "Reference": "ref-" + run_id[-6:], "SpecificContent": {"k": 1}}})
    tx1 = http.request(app + "/odata/Queues/UiPathODataSvc.StartTransaction", method="POST", headers=m_folder_hdrs,
                       body={"transactionData": {"Name": q_name}})
    check(tx1["Id"] == item0["Id"] and tx1["Status"] == "InProgress" and tx1["RetryNumber"] == 0,
          f"First StartTransaction mismatch: {tx1}")
    http.request(app + f"/odata/QueueItems({tx1['Id']})/UiPathODataSvc.SetTransactionProgress",
                 method="POST", headers=m_folder_hdrs, body={"progress": "step-1"})
    http.request(app + f"/odata/Queues({tx1['Id']})/UiPathODataSvc.SetTransactionResult",
                 method="POST", headers=m_folder_hdrs,
                 body={"transactionResult": {"IsSuccessful": False,
                                             "ProcessingException": {"Type": "ApplicationException", "Reason": "transient"}}})
    tx2 = http.request(app + "/odata/Queues/UiPathODataSvc.StartTransaction", method="POST", headers=m_folder_hdrs,
                       body={"transactionData": {"Name": q_name}})
    check(tx2["RetryNumber"] == 1 and tx2["AncestorId"] == tx1["Id"],
          f"Auto-retry StartTransaction mismatch: {tx2}")
    http.request(app + "/odata/Queues/UiPathODataSvc.StartTransaction", method="POST", headers=m_folder_hdrs,
                 body={"transactionData": {"Name": q_name}}, status=204)
    http.request(app + f"/odata/Queues({tx2['Id']})/UiPathODataSvc.SetTransactionResult",
                 method="POST", headers=m_folder_hdrs,
                 body={"transactionResult": {"IsSuccessful": True, "Output": {"InvoiceTotal": 42}}})
    hist = http.request(app + f"/odata/QueueItems({tx2['Id']})/UiPathODataSvc.GetItemProcessingHistory", headers=headers)
    check([h["Status"] for h in hist["value"]] == ["Retried", "Successful"]
          and hist["value"][1]["Output"]["InvoiceTotal"] == 42,
          f"GetItemProcessingHistory mismatch: {hist}")

    log_entry = json.dumps({"message": "CleanFlow completed " + run_id, "level": "Info",
                            "processName": "Acme.CleanFlow", "jobKey": job["Key"]})
    http.request(app + "/api/Logs/SubmitLogs", method="POST", headers=m_bearer, body=[log_entry])
    logs = http.request(app + f"/odata/RobotLogs?$filter=JobKey%20eq%20{job['Key']}", headers=bearer)
    check(len(logs["value"]) == 1 and logs["value"][0]["Level"] == "Info"
          and "CleanFlow completed" in logs["value"][0]["Message"],
          f"RobotLogs query mismatch: {logs}")

    http.request(app + "/api/RobotsService/SubmitJobState", method="POST", headers=robot_hdrs,
                 body=[{"jobKey": job["Key"], "jobState": "Successful", "robotState": "Available"}])
    http.request(app + "/api/RobotsService/StopService", method="POST", headers=robot_hdrs, body={"heartbeats": []}, status=204)

    # 5. Cleanup Priority 1 test entities.
    http.request(app + f"/odata/Releases({rel['Id']})", method="DELETE", headers=headers, status=204)
    http.request(app + "/odata/Processes('Acme.CleanFlow:1.0.0')", method="DELETE", headers=headers, status=204)
    http.request(app + "/odata/Processes('Acme.CleanFlow:1.1.0')", method="DELETE", headers=headers, status=204)
    http.request(app + "/odata/Libraries('Acme.Activities:1.0.0')", method="DELETE", headers=bearer, status=204)
    http.request(app + f"/odata/QueueDefinitions({qdef['Id']})", method="DELETE", headers=headers, status=204)
    http.request(app + f"/odata/Assets({asset['Id']})", method="DELETE", headers=headers, status=204)
    http.request(app + f"/odata/Folders({fid})/UiPath.Server.Configuration.OData.RemoveMachinesFromFolder",
                 method="POST", headers=bearer, body={"machineIds": [machine["Id"]]})
    http.request(app + f"/odata/Machines({machine['Id']})", method="DELETE", headers=bearer, status=204)
    http.request(app + f"/odata/Folders({fid})", method="DELETE", headers=bearer, status=204)


def exercise_priority2_daily_use(http, app, issuer, bearer, fixture, run_id):
    headers = {**bearer, "X-UIPATH-OrganizationUnitId": "1"}

    # 1. Single-origin Web Console, Settings, Tenants, /identity proxy & OIDC PKCE (S256) login.
    html = http.request(app + "/")
    check("UiPath Orchestrator" in html and "startPkceLogin" in html, "Built-in Web Console HTML mismatch.")
    auth_cfg = http.request(app + "/odata/Settings/UiPath.Server.Configuration.OData.GetAuthenticationSettings")
    check("Auth.ExternalLogoutUrl" in auth_cfg.get("Keys", []), f"GetAuthenticationSettings mismatch: {auth_cfg}")
    proxied_disco = http.request(app + "/identity/.well-known/openid-configuration")
    check(proxied_disco["authorization_endpoint"] == app + "/identity/connect/authorize", f"Proxy discovery mismatch: {proxied_disco}")

    pkce_client = "744bb958-ae15-4d8d-8a0a-9d480d73e00d"
    verifier = "e2e_pkce_verifier_secret_with_at_least_43_chars_" + run_id[-8:]
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
    redirect_uri = app + "/oidc/login"
    auth_url = (
        f"{app}/identity/connect/authorize?client_id={pkce_client}&redirect_uri={urllib.parse.quote(redirect_uri, safe='')}"
        f"&response_type=code&scope=openid%20profile%20email%20offline_access%20OrchestratorApiUserAccess"
        f"&state=st1&nonce=nc1&code_challenge={challenge}&code_challenge_method=S256&acr_values=tenant:RustPortTest"
    )
    st1, hdr1, _ = http.raw_open(auth_url)
    check(st1 == 302 and "/Account/Login" in hdr1.get("location", ""), f"Expected login redirect, got {st1} {hdr1}")
    st2, hdr2, _ = http.raw_open(
        app + "/identity/Account/Login",
        method="POST",
        form={
            "tenant": "RustPortTest",
            "username": "port-admin",
            "password": "PortTestUser!23",
            "ReturnUrl": "/identity/connect/authorize?" + auth_url.split("?", 1)[1],
        },
    )
    check(st2 == 302 and hdr2.get("location", "").startswith(redirect_uri), f"PKCE login failed: {st2} {hdr2}")
    cb_qs = urllib.parse.parse_qs(urllib.parse.urlsplit(hdr2["location"]).query)
    code = cb_qs["code"][0]
    pkce_tokens = http.request(
        app + "/identity/connect/token",
        method="POST",
        form={
            "grant_type": "authorization_code",
            "client_id": pkce_client,
            "code": code,
            "redirect_uri": redirect_uri,
            "code_verifier": verifier,
        },
    )
    user_bearer = {"Authorization": "Bearer " + pkce_tokens["access_token"]}
    check("id_token" in pkce_tokens and "refresh_token" in pkce_tokens, "Expected id_token + refresh_token from PKCE exchange.")
    refreshed = http.request(
        app + "/identity/connect/token",
        method="POST",
        form={"grant_type": "refresh_token", "client_id": pkce_client, "refresh_token": pkce_tokens["refresh_token"]},
    )
    check(bool(refreshed.get("access_token")), "Refresh token rotation failed.")
    cur_user = http.request(app + "/odata/Users/UiPath.Server.Configuration.OData.GetCurrentUser", headers=user_bearer)
    check(cur_user["UserName"] == "port-admin", f"GetCurrentUser mismatch: {cur_user}")
    cur_perms = http.request(app + "/odata/Users/UiPath.Server.Configuration.OData.GetCurrentPermissions",
                             headers={**user_bearer, "X-UIPATH-OrganizationUnitId": "1"})
    check("Jobs.View" in cur_perms["Permissions"] and "Assets.View" in cur_perms["Permissions"],
          f"DirectoryGroup Administrators permission inheritance failed: {cur_perms}")
    nav_folders = http.request(app + "/api/FoldersNavigation/GetFoldersForCurrentUser", headers=user_bearer)
    check(any(f["Id"] == 1 and f["IsSelectable"] for f in nav_folders["PageItems"]),
          f"FoldersNavigation missing Shared for port-admin: {nav_folders}")

    ropc_login = http.request(app + "/api/Account/Authenticate", method="POST",
                              body={"tenancyName": "RustPortTest", "usernameOrEmailAddress": "port-admin", "password": "PortTestUser!23"})
    check(ropc_login["success"] is True and bool(ropc_login["result"]), f"/api/Account/Authenticate failed: {ropc_login}")

    # 2. Folder Hierarchy, Roles, Users, MoveFolder & Inherited Folder Permissions.
    tag = run_id[-8:]
    parent_folder = http.request(app + "/odata/Folders", method="POST", headers=bearer, status=201,
                                 body={"DisplayName": "Parent_" + tag, "ProvisionType": "Modern", "PermissionModel": "FineGrained"})
    temp_root = http.request(app + "/odata/Folders", method="POST", headers=bearer, status=201,
                             body={"DisplayName": "Child_" + tag, "ProvisionType": "Modern", "PermissionModel": "FineGrained"})
    http.request(app + f"/odata/Folders({temp_root['Id']})/UiPath.Server.Configuration.OData.MoveFolder?targetParentId={parent_folder['Id']}",
                 method="PUT", headers=bearer, status=204)
    moved = http.request(app + f"/odata/Folders({temp_root['Id']})", headers=bearer)
    check(moved["ParentId"] == parent_folder["Id"] and moved["FullyQualifiedName"] == f"Parent_{tag}/Child_{tag}",
          f"MoveFolder failed: {moved}")

    custom_role = http.request(app + "/odata/Roles", method="POST", headers=bearer, status=201,
                               body={"Name": "FolderAssets_" + tag, "DisplayName": "Folder Assets", "Type": "Folder",
                                     "Permissions": ["Assets.View", "Assets.Create", "Assets.Delete"]})
    new_user = http.request(app + "/odata/Users", method="POST", headers=bearer, status=201,
                            body={"UserName": "u_" + tag, "Name": "Sub", "Surname": "User",
                                  "EmailAddress": f"u_{tag}@example.test", "Password": "LeafPass!123"})
    http.request(app + "/odata/Folders/UiPath.Server.Configuration.OData.AssignUsers", method="POST", headers=bearer, status=204,
                 body={"assignments": {"UserIds": [new_user["Id"]],
                                       "RolesPerFolder": [{"FolderId": parent_folder["Id"], "RoleIds": [custom_role["Id"]]}]}})
    inh = http.request(app + f"/odata/Folders/UiPath.Server.Configuration.OData.GetUsersForFolder(key={moved['Id']},includeInherited=true)",
                       headers=bearer)
    check(any(u["Id"] == new_user["Id"] and u["IsInherited"] is True for u in inh["value"]),
          f"GetUsersForFolder includeInherited failed: {inh}")
    leaf_auth = http.request(app + "/api/Account/Authenticate", method="POST",
                             body={"tenancyName": "RustPortTest", "usernameOrEmailAddress": "u_" + tag, "password": "LeafPass!123"})
    leaf_bearer = {"Authorization": "Bearer " + leaf_auth["result"]}
    leaf_nav = http.request(app + "/api/FoldersNavigation/GetFoldersForCurrentUser", headers=leaf_bearer)
    check(any(f["Id"] == moved["Id"] and f["IsSelectable"] for f in leaf_nav["PageItems"]),
          f"Inherited subfolder not selectable in FoldersNavigation: {leaf_nav}")
    sub_asset = http.request(app + "/odata/Assets", method="POST",
                             headers={**leaf_bearer, "X-UIPATH-OrganizationUnitId": str(moved["Id"])}, status=201,
                             body={"Name": "SubAsset_" + tag, "ValueScope": "Global", "ValueType": "Text", "StringValue": "inherited-ok"})
    check(sub_asset["StringValue"] == "inherited-ok", "Subfolder asset creation via inherited role failed.")

    # 3. CredentialStores, AES-256 Encrypted Credential Asset, PerRobot SetRobotAssetByRobotKey & GetAssetsAcrossFolders.
    stores = http.request(app + "/odata/CredentialStores", headers=bearer)
    check(any(st["Type"] == "Database" for st in stores["value"]), f"CredentialStores missing Database store: {stores}")
    def_store = http.request(app + "/odata/CredentialStores/UiPath.Server.Configuration.OData.GetDefaultStoreForResourceType(resourceType='AssetCredential')",
                             headers=bearer)
    check(def_store["ResourceType"] == "AssetCredential", f"Default CredentialStore mismatch: {def_store}")

    secret_pw = "SuperSecret!Pw_" + tag
    cred_asset = http.request(app + "/odata/Assets", method="POST", headers=headers, status=201,
                              body={"Name": "Cred_" + tag, "ValueScope": "Global", "ValueType": "Credential",
                                    "CredentialUsername": "svc-" + tag, "CredentialPassword": secret_pw})
    check(cred_asset["CredentialUsername"] == "svc-" + tag and cred_asset["CredentialPassword"] == "",
          f"Management Credential Asset leaked or missing password redaction: {cred_asset}")
    if fixture is not None:
        raw_db_val = sql_fixture.sql(fixture["container"], fixture["database"],
                                     f"SELECT Value FROM dbo.AssetValues WHERE AssetId={cred_asset['Id']} AND IsDeleted=0")
        check(secret_pw not in raw_db_val and '"Password"' in raw_db_val,
              f"Credential password in SQL was not encrypted: {raw_db_val}")

    machine = http.request(app + "/odata/Machines", method="POST", headers=bearer, status=201,
                           body={"Name": "CredBot-" + tag, "Type": "Standard", "Scope": "Shared", "UnattendedSlots": 1})
    http.request(app + "/odata/Folders/UiPath.Server.Configuration.OData.AssignMachines", method="POST", headers=bearer,
                 body={"assignments": {"MachineIds": [machine["Id"]], "FolderIds": [1]}})
    rtok = http.token(issuer, machine["Key"], machine["ClientSecret"],
                      "OR.Assets.Read OR.Assets.Write")
    rb_hdrs = {"Authorization": "Bearer " + rtok["access_token"], "X-UIPATH-OrganizationUnitId": "1"}
    cred_rt = http.request(app + "/odata/Assets/UiPath.Server.Configuration.OData.GetRobotAssetByNameForRobotKey",
                           method="POST", headers=rb_hdrs,
                           body={"assetName": cred_asset["Name"], "robotKey": machine["Key"]})
    check(cred_rt["CredentialUsername"] == "svc-" + tag and cred_rt["CredentialPassword"] == secret_pw,
          f"Robot Credential decryption mismatch: {cred_rt}")

    pr_asset = http.request(app + "/odata/Assets", method="POST", headers=headers, status=201,
                            body={"Name": "PerBot_" + tag, "ValueScope": "PerRobot", "ValueType": "Text",
                                  "HasDefaultValue": True, "StringValue": "default-v"})
    http.request(app + "/odata/Assets/UiPath.Server.Configuration.OData.SetRobotAssetByRobotKey", method="POST", headers=rb_hdrs,
                 body={"robotKey": machine["Key"], "robotAsset": {"Name": pr_asset["Name"], "StringValue": "updated-v"}})
    pr_rt = http.request(app + "/odata/Assets/UiPath.Server.Configuration.OData.GetRobotAssetByNameForRobotKey",
                         method="POST", headers=rb_hdrs,
                         body={"assetName": pr_asset["Name"], "robotKey": machine["Key"]})
    check(pr_rt["StringValue"] == "updated-v", f"SetRobotAssetByRobotKey mismatch: {pr_rt}")
    across = http.request(app + "/odata/Assets/UiPath.Server.Configuration.OData.GetAssetsAcrossFolders", headers=user_bearer)
    check(any(a["Name"] == cred_asset["Name"] for a in across["value"]), f"GetAssetsAcrossFolders missing asset: {across}")

    # 4. Calendars, Time Triggers, Queue Triggers, RestartJob & Quick-Wins.
    sched_folder = http.request(app + "/odata/Folders", method="POST", headers=bearer, status=201,
                                body={"DisplayName": "SchedLab_" + tag, "ProvisionType": "Modern",
                                      "PermissionModel": "InheritFromTenant"})
    assign_port_test_to_folder(http, app, bearer, sched_folder["Id"])
    s_headers = {**bearer, "X-UIPATH-OrganizationUnitId": str(sched_folder["Id"])}
    cal = http.request(app + "/odata/Calendars", method="POST", headers=bearer, status=201,
                       body={"Name": "Cal_" + tag, "ExcludedDates": ["2099-12-25"]})
    cal_exists = http.request(app + "/odata/Calendars/UiPath.Server.Configuration.OData.CalendarExists",
                              method="POST", headers=bearer, body={"calendarName": "Cal_" + tag})
    check(cal_exists["value"] is True, f"CalendarExists failed: {cal_exists}")

    pjson = {"main": "Main.xaml", "targetFramework": "Windows", "projectType": "Process"}
    pkg_bytes = build_test_nupkg("Acme.SchedFlow", "1.0.0", "", pjson)
    raw_p, ct_p = multipart_file_body("Acme.SchedFlow.1.0.0.nupkg", pkg_bytes)
    http.request(app + "/odata/Processes/UiPath.Server.Configuration.OData.UploadPackage",
                 method="POST", headers={**s_headers, "Content-Type": ct_p}, raw_body=raw_p)
    http.request(app + "/odata/Processes/UiPath.Server.Configuration.OData.SetArguments",
                 method="POST", headers=s_headers, status=204,
                 body={"key": "Acme.SchedFlow:1.0.0", "arguments": {"Input": '[{"name":"in_Tag"}]'}})
    srel = http.request(app + "/odata/Releases", method="POST", headers=s_headers, status=201,
                        body={"Name": "SchedRel-" + tag, "ProcessKey": "Acme.SchedFlow", "ProcessVersion": "1.0.0"})
    http.request(app + f"/odata/Releases({srel['Id']})", method="PATCH", headers=s_headers,
                 body={"Description": "patched-rel"})
    http.request(app + "/odata/Releases/UiPath.Server.Configuration.OData.UpdateToLatestPackageVersionBulk",
                 method="POST", headers=s_headers, body={"releaseIds": [srel["Id"]]})

    for zone, month, hour in [("Eastern Standard Time", 7, 13), ("America/New_York", 1, 14)]:
        now = datetime.now(timezone.utc)
        expected = datetime(now.year, month, 1, hour, tzinfo=timezone.utc)
        if expected <= now:
            expected = expected.replace(year=now.year + 1)
        preview = http.request(app + "/odata/ProcessSchedules", method="POST", headers=s_headers, status=201,
                               body={"Name": f"DST-{month}-{tag}", "Enabled": True, "ReleaseId": srel["Id"],
                                     "TimeZoneId": zone, "StartProcessCron": f"0 0 9 1 {month} ?"})
        check(preview["TimeZoneIana"] == "America/New_York" and
              datetime.fromisoformat(preview["StartProcessNextOccurrence"]) == expected,
              f"Time Trigger returned an incorrect UTC preview for {zone}, month {month}.")
        http.request(app + f"/odata/ProcessSchedules({preview['Id']})", method="DELETE", headers=s_headers, status=204)

    window_start = int(time.time()) - 1
    tsched = http.request(app + "/odata/ProcessSchedules", method="POST", headers=s_headers, status=201,
                          body={"Name": "TimeTrig_" + tag, "Enabled": True, "ReleaseId": srel["Id"],
                                "StartProcessCron": "0/2 * * * * ?", "UseCalendar": True, "CalendarId": cal["Id"]})
    deadline = time.monotonic() + 12
    jobs_url = app + f"/odata/Jobs?$filter=ReleaseName%20eq%20'{urllib.parse.quote(srel['Name'])}'"
    while time.monotonic() < deadline:
        sched_jobs = [j for j in http.request(jobs_url, headers=s_headers)["value"]
                      if j["StartingScheduleId"] == tsched["Id"]]
        if len(sched_jobs) >= 3:
            break
        time.sleep(0.2)
    http.request(app + "/odata/ProcessSchedules/UiPath.Server.Configuration.OData.SetEnabled",
                 method="POST", headers=s_headers, status=204, body={"scheduleIds": [tsched["Id"]], "enabled": False})
    sched_jobs = [j for j in http.request(jobs_url, headers=s_headers)["value"] if j["StartingScheduleId"] == tsched["Id"]]
    slots = set()
    for epoch in range(window_start, int(time.time()) + 2):
        if epoch % 2 == 0:
            digest = hashlib.sha1(uuid.UUID(tsched["Key"]).bytes + epoch.to_bytes(8, "big")).digest()
            slots.add(str(uuid.UUID(bytes=digest[:16], version=5)))
    batches = [j["BatchExecutionKey"].lower() for j in sched_jobs]
    check(len(batches) >= 3 and len(set(batches)) == len(batches) and set(batches) <= slots
          and all(j["SourceType"] == "Schedule" for j in sched_jobs),
          f"Incorrect time trigger admissions: {len(batches)} jobs, {len(set(batches))} distinct batches, "
          f"{len(set(batches) - slots)} unexpected occurrence keys.")
    print(f"Verified {len(batches)} distinct time trigger occurrences across two Orchestrator instances.")
    active_sched = [j["Id"] for j in http.request(app + f"/odata/Jobs?$filter=ReleaseName%20eq%20'{urllib.parse.quote(srel['Name'])}'", headers=s_headers)["value"]
                    if j["State"] in ("Pending", "Running")]
    if active_sched:
        http.request(app + "/odata/Jobs/UiPath.Server.Configuration.OData.StopJobs",
                     method="POST", headers=s_headers, body={"jobIds": active_sched, "strategy": "Kill"})

    tq = http.request(app + "/odata/QueueDefinitions", method="POST", headers=s_headers, status=201,
                      body={"Name": "TrigQ-" + tag})
    qsched = http.request(app + "/odata/ProcessSchedules", method="POST", headers=s_headers, status=201,
                          body={"Name": "QueueTrig_" + tag, "Enabled": True, "ReleaseId": srel["Id"],
                                "QueueDefinitionId": tq["Id"], "ItemsActivationThreshold": 2,
                                "ItemsPerJobActivationTarget": 2, "MaxJobsForActivation": 2})
    http.request(app + "/odata/Queues/UiPathODataSvc.AddQueueItem", method="POST", headers=s_headers, status=201,
                 body={"itemData": {"Name": tq["Name"], "Reference": "qt-1-" + tag}})
    http.request(app + "/odata/Queues/UiPathODataSvc.AddQueueItem", method="POST", headers=s_headers, status=201,
                 body={"itemData": {"Name": tq["Name"], "Reference": "qt-2-" + tag}})
    deadline = time.monotonic() + 6
    q_jobs = []
    while time.monotonic() < deadline:
        jobs = http.request(app + f"/odata/Jobs?$filter=ReleaseName%20eq%20'{urllib.parse.quote(srel['Name'])}'", headers=s_headers)["value"]
        q_jobs = [j for j in jobs if j["SourceType"] == "Queue"]
        if q_jobs:
            break
        time.sleep(0.3)
    check(len(q_jobs) == 1, "Two pending items should start exactly one queue job.")
    # Give both workers at least two further ticks with unchanged demand.
    time.sleep(2.2)
    http.request(app + "/odata/ProcessSchedules/UiPath.Server.Configuration.OData.SetEnabled",
                 method="POST", headers=s_headers, status=204, body={"scheduleIds": [qsched["Id"]], "enabled": False})
    queue_jobs = [j for j in http.request(jobs_url, headers=s_headers)["value"]
                  if j["StartingScheduleId"] == qsched["Id"]]
    check(len(queue_jobs) == 1 and queue_jobs[0]["SourceType"] == "Queue",
          "Scheduler replicas exceeded the queue's demand of one job.")

    # Stop remaining active jobs on srel and test RestartJob + quick-wins.
    active_ids = [j["Id"] for j in http.request(app + f"/odata/Jobs?$filter=ReleaseName%20eq%20'{urllib.parse.quote(srel['Name'])}'", headers=s_headers)["value"]
                  if j["State"] in ("Pending", "Running")]
    if active_ids:
        http.request(app + "/odata/Jobs/UiPath.Server.Configuration.OData.StopJobs",
                     method="POST", headers=s_headers, body={"jobIds": active_ids, "strategy": "Kill"})
    restarted = http.request(app + "/odata/Jobs/UiPath.Server.Configuration.OData.RestartJob",
                             method="POST", headers=s_headers, status=201, body={"jobId": q_jobs[0]["Id"]})
    check(restarted["Id"] != q_jobs[0]["Id"] and restarted["State"] == "Pending", f"RestartJob mismatch: {restarted}")
    http.request(app + f"/odata/Jobs({restarted['Id']})/UiPath.Server.Configuration.OData.StopJob",
                 method="POST", headers=s_headers, body={"strategy": "Kill"})

    rt_folder = http.request(app + "/odata/Machines/UiPath.Server.Configuration.OData.GetRuntimesForFolder(folderId=1)", headers=bearer)
    check(any(m["MachineId"] == machine["Id"] for m in rt_folder["value"]), f"GetRuntimesForFolder mismatch: {rt_folder}")
    http.request(app + f"/odata/Machines({machine['Id']})", method="PATCH", headers=bearer, body={"Description": "patched-m"})
    log_cnt = http.request(app + "/odata/RobotLogs/UiPath.Server.Configuration.OData.GetTotalCount", headers=bearer)
    check(isinstance(log_cnt.get("value"), int), f"RobotLogs/GetTotalCount mismatch: {log_cnt}")

    # 5. Cleanup Priority 2 entities.
    http.request(app + f"/odata/ProcessSchedules({tsched['Id']})", method="DELETE", headers=s_headers, status=204)
    http.request(app + f"/odata/ProcessSchedules({qsched['Id']})", method="DELETE", headers=s_headers, status=204)
    http.request(app + f"/odata/Calendars({cal['Id']})", method="DELETE", headers=bearer, status=204)
    http.request(app + f"/odata/Releases({srel['Id']})", method="DELETE", headers=s_headers, status=204)
    http.request(app + "/odata/Processes('Acme.SchedFlow:1.0.0')", method="DELETE", headers=s_headers, status=204)
    http.request(app + f"/odata/QueueDefinitions({tq['Id']})", method="DELETE", headers=s_headers, status=204)
    http.request(app + f"/odata/Folders({sched_folder['Id']})", method="DELETE", headers=bearer, status=204)
    http.request(app + f"/odata/Assets({cred_asset['Id']})", method="DELETE", headers=headers, status=204)
    http.request(app + f"/odata/Assets({pr_asset['Id']})", method="DELETE", headers=headers, status=204)
    http.request(app + f"/odata/Assets({sub_asset['Id']})", method="DELETE",
                 headers={**leaf_bearer, "X-UIPATH-OrganizationUnitId": str(moved["Id"])}, status=204)
    http.request(app + f"/odata/Users({new_user['Id']})", method="DELETE", headers=bearer, status=204)
    http.request(app + f"/odata/Roles({custom_role['Id']})", method="DELETE", headers=bearer, status=204)
    http.request(app + f"/odata/Folders({moved['Id']})", method="DELETE", headers=bearer, status=204)
    http.request(app + f"/odata/Folders({parent_folder['Id']})", method="DELETE", headers=bearer, status=204)
    http.request(app + "/odata/Machines/UiPath.Server.Configuration.OData.DeleteBulk",
                 method="POST", headers=bearer, status=204, body={"machineIds": [machine["Id"]]})


def run(args):
    identity_bin, catalog_bin, app_bin = build_binaries(args.bin_dir)
    with tempfile.TemporaryDirectory(prefix="uipath-native-e2e-") as session, ExitStack() as stack:
        temp = Path(session)
        keys = temp / "keys"
        keys.mkdir(mode=0o700)
        prepare_keys(keys)
        fixture = stack.enter_context(database(args, temp))
        if args.rust_tests:
            run_rust_tests(fixture, temp, args.sql_port)
        reservations = [stack.enter_context(socket.socket()) for _ in range(3)]
        for reservation in reservations:
            reservation.bind(("127.0.0.1", 0))
        binds = [f"127.0.0.1:{s.getsockname()[1]}" for s in reservations]
        public = [f"https://localhost:{s.getsockname()[1]}" for s in reservations]
        issuer = public[0] + "/identity"
        catalog, app = public[1:]
        env = {**os.environ, "NATIVE_E2E_SQL": fixture["connection"],
               "NO_PROXY": ",".join(filter(None, [os.environ.get("NO_PROXY"), "127.0.0.1", "localhost", "::1"]))}
        ca = str(keys / "ca.pem")
        http = Http(ca)
        identity_config = write_json(temp / "identity.json", {"issuer": issuer, "key_id": "native-e2e", "signing_key_pem_file": str(keys / "signing.pem"), "database_env": "NATIVE_E2E_SQL"})
        identity = start(stack, temp, identity_bin, [], {**env, "UIPATH_IDENTITY_CONFIG": identity_config,
            "UIPATH_IDENTITY_BIND": binds[0], "UIPATH_IDENTITY_TLS_CERT": str(keys / "tls.pem"), "UIPATH_IDENTITY_TLS_KEY": str(keys / "tls.key")}, reservations[0])
        doc = ready(http, identity, "Identity", issuer + "/.well-known/openid-configuration")
        check(doc["issuer"] == issuer and doc["token_endpoint"] == issuer + "/connect/token", "Issuer discovery is inconsistent.")
        jwks = http.request(doc["jwks_uri"])
        check(len(jwks["keys"]) == 1 and jwks["keys"][0]["alg"] == "RS256", "Expected the fresh public signing key.")
        catalog_config = write_json(temp / "catalog.json", {"bind": binds[1], "databaseEnv": "NATIVE_E2E_SQL", "authority": issuer,
            "caPem": ca, "audience": "catalog", "s2sAudience": "catalog-s2s", "tlsCertificate": str(keys / "tls.pem"), "tlsPrivateKey": str(keys / "tls.key")})
        def start_catalog(reservation=None):
            process = start(stack, temp, catalog_bin, [catalog_config], env, reservation)
            ready(http, process, "Resource Catalog", catalog + "/health")
            return process

        catalog_process = start_catalog(reservations[1])
        app_config = write_json(temp / "orchestrator.json", {"bind": binds[2], "public_url": app, "identity_authority": issuer,
            "database_env": "NATIVE_E2E_SQL", "ca_pem": ca, "tls_certificate": str(keys / "tls.pem"), "tls_private_key": str(keys / "tls.key"),
            "package_storage_dir": str(temp / "packages"), "asset_encryption_enabled": False,
            "encryption_key": "kaKf69Hx4WW4jnvygTy1SyzqWBLOn3HFjRISzxQkPOQ=",
            "catalog": {"message_url": catalog + "/api/messagebus",
                "publishers": [{"tenant": PARTITION, "client_id": PUBLISHER, "secret_env": "NATIVE_E2E_PUBLISHER_SECRET"}]}})
        def start_orchestrator(reservation=None):
            process = start(stack, temp, app_bin, [app_config], {**env, "NATIVE_E2E_PUBLISHER_SECRET": PUBLISHER_SECRET}, reservation)
            ready(http, process, "Orchestrator", app + "/api/status")
            return process

        app_process = start_orchestrator(reservations[2])
        directory = http.request(app + "/odata/")
        model = http.request(directory["@odata.context"])
        check(directory["@odata.context"] == app + "/odata/$metadata" and model["$Version"] == "4.0",
              "The service document must link to this deployment's native OData model.")
        model_namespace, container_name = model["$EntityContainer"].rsplit(".", 1)
        entity_sets = {key for key in model[model_namespace][container_name] if not key.startswith("$")}
        check(entity_sets == {entry["name"] for entry in directory["value"]} == {"Assets", "Calendars", "CredentialStores", "Folders", "Jobs", "Libraries", "Machines", "Permissions", "ProcessSchedules", "Processes", "QueueDefinitions", "QueueItems", "Queues", "Releases", "RobotLogs", "Roles", "Sessions", "Settings", "Tenants", "Users"},
              "OData discovery must describe the ported resources.")
        check(http.token(issuer, CLIENT, "incorrect-fixture-secret", "OR.Jobs.Read", status=400) == {"error": "invalid_client"}, "Issuer accepted incorrect credentials.")
        check(http.token(issuer, CLIENT, SECRET, "MB.Subscriber.ResourceCatalog", status=400) == {"error": "invalid_scope"}, "Public app was permitted the message publisher scope.")
        publisher = http.token(issuer, PUBLISHER, PUBLISHER_SECRET, "MB.Subscriber.ResourceCatalog")["access_token"]
        provision_folders(http, catalog, publisher)
        http.request(app + "/odata/Jobs", headers={"Authorization": "Bearer " + publisher, "X-UIPATH-OrganizationUnitId": "1"}, status=401)
        issued = http.token(issuer, CLIENT, SECRET, "OR.Execution.Read OR.Execution.Write OR.Jobs.Read OR.Jobs.Write OR.Queues.Read OR.Queues.Write OR.Assets.Read OR.Assets.Write OR.Machines.Read OR.Machines.Write OR.Robots.Read OR.Robots.Write OR.Folders.Read OR.Folders.Write OR.Users.Read OR.Users.Write OR.Settings.Read OR.Settings.Write OR.Monitoring.Read OR.Monitoring.Write RCS.FolderAuthorization")
        introspection = doc["introspection_endpoint"]
        check(introspection == issuer + "/connect/introspect", "Unexpected introspection URI.")
        active = http.introspect(introspection, issued["access_token"])
        check(active["active"] is True and active["client_id"] == CLIENT and active["prt_id"] == PARTITION,
              "The registered API could not introspect its native token.")
        check(set(active["scope"].split()) == set(issued["scope"].split()) - {"RCS.FolderAuthorization"},
              "Introspection returned a different set of scopes than those granted to Orchestrator.")
        check(http.introspect(introspection, publisher) == {"active": False}, "Introspection accepted a different audience.")
        http.introspect(introspection, issued["access_token"], "incorrect-fixture-secret", status=401)
        bearer = {"Authorization": "Bearer " + issued["access_token"]}
        headers = {**bearer, "X-UIPATH-OrganizationUnitId": "1"}
        run_id = "port-e2e-" + uuid.uuid4().hex
        exercise_jobs(http, app, headers, run_id)
        exercise_queues(http, app, headers, run_id)
        exercise_robot_machine(http, app, issuer, ca, bearer, fixture, run_id)

        def recover_delivery(entity_key):
            key = uuid.UUID(entity_key)
            query = f"""SELECT COALESCE(MAX(d.Retries),0) FROM dbo.LedgerDeliveries d
                JOIN dbo.Ledger l ON l.LedgerId=d.LedgerId WHERE d.SubscriberId=N'rust-orchestrator.resource-catalog'
                AND l.EntityId=N'{key}' AND l.TenantKey='{PARTITION}' AND l.EventName=N'com.uipath.resourcecatalog.entity.created';"""
            deadline = time.monotonic() + 25
            while int(sql_fixture.sql(fixture["container"], fixture["database"], query)) < 1:
                check(time.monotonic() < deadline, "The committed asset event was not scheduled for redelivery.")
                time.sleep(0.3)
            stop(app_process)
            start_catalog()
            start_orchestrator()

        stop(catalog_process)
        exercise_assets(http, app, catalog, bearer, run_id, recover_delivery)
        exercise_priority1_workflow(http, app, issuer, bearer, fixture, run_id)
        with socket.socket() as replica_port:
            replica_port.bind(("127.0.0.1", 0))
            port = replica_port.getsockname()[1]
            replica_config = json.loads(Path(app_config).read_text(encoding="utf-8"))
            replica_config["bind"] = f"127.0.0.1:{port}"
            config_path = write_json(temp / "replica.json", replica_config)
            replica = start(stack, temp, app_bin, [config_path],
                            {**env, "NATIVE_E2E_PUBLISHER_SECRET": PUBLISHER_SECRET}, replica_port)
            ready(http, replica, "Orchestrator replica", f"https://localhost:{port}/api/status")
        exercise_priority2_daily_use(http, app, issuer, bearer, fixture, run_id)
        check(replica.poll() is None, "Second scheduler exited during the replication tests.")
        print("Verified OIDC PKCE/ROPC, inherited folders, AES Credential assets, Schedules/Triggers, NuGet feeds, jobs, queues and outbox recovery.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture", type=Path, help="Existing private directory containing sql_fixture.py's fixture.json")
    parser.add_argument("--source", default="UiPath", help="Local 23.4 SQL database containing dbo, identity and resx schemas to clone when no fixture is supplied")
    parser.add_argument("--container", default="mssql-mssql-1")
    parser.add_argument("--sql-port", type=int, default=1433)
    parser.add_argument("--bin-dir", type=Path, help="Use prebuilt binaries from this directory instead of cargo build")
    parser.add_argument("--rust-tests", action="store_true", help="Also run the complete Rust suite, including SQL and separate Catalog/Orchestrator databases")
    try:
        run(parser.parse_args())
    except (OSError, KeyError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        sys.exit(str(exc))
