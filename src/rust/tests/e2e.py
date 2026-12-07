"""Exercise the three native services against a disposable UiPath 23.4 SQL schema."""

import argparse
from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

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


class Http:
    def __init__(self, ca):
        tls = ssl.create_default_context(cafile=str(ca))
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect(),
                                                   urllib.request.HTTPSHandler(context=tls))

    def request(self, url, *, method="GET", headers=None, body=None, form=None, status=200):
        request_headers = dict(headers or {})
        data = None
        if body is not None:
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
                except (ValueError, UnicodeError):
                    pass
                raise RuntimeError(f"{method} {urllib.parse.urlsplit(url).path}: expected HTTP {status}, got {response.status}.{public_reason}")
            if not raw:
                return None
            if "json" in response.headers.get("Content-Type", "").lower():
                return json.loads(raw)
            return raw.decode("utf-8")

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


@contextmanager
def database(args, temp):
    owned = args.fixture is None
    directory = args.fixture or temp / "sql"
    if owned:
        sql_fixture.create(directory, args.source, args.container, args.sql_port)
    try:
        config = sql_fixture.load(directory)
        marker = sql_fixture.sql(config["container"], config["database"],
                                 "SELECT CONVERT(nvarchar(64),value) FROM sys.extended_properties WHERE class=0 AND name=N'RustPortTestOwner';")
        check(config["database"].startswith("Rust234Test_") and marker == config["marker"], "Expected a marked disposable SQL fixture.")
        for seed in ("crates/orchestrator-core/tests/seed-23.4.sql", "app/src/queues/seed-23.4.sql",
                     "crates/orchestrator-identity/tests/fixture_23_4.sql", "tests/folder-access-23.4.sql"):
            sql_fixture.sql(config["container"], config["database"], (ROOT / seed).read_text(encoding="utf-8"))
        yield config
    finally:
        if owned:
            sql_fixture.remove(directory)


def run_rust_tests(fixture, temp, port):
    # Exercise resx access separately from Orchestrator role lookup.
    catalog_dir = temp / "catalog-sql"
    sql_fixture.create(catalog_dir, fixture["source"], fixture["container"], port)
    try:
        catalog = sql_fixture.load(catalog_dir)
        env = {**os.environ, "ORCHESTRATOR_TEST_SQL": fixture["connection"],
               "UIPATH_RUST_IDENTITY_TEST_SQL": fixture["connection"],
               "CATALOG_TEST_DB": catalog["connection"], "CATALOG_TEST_ORCHESTRATOR_DB": fixture["connection"]}
        subprocess.run(["cargo", "test", "--workspace", "--locked", "--", "--include-ignored", "--test-threads=1"],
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


def exercise_jobs(http, app, headers, run_id):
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
    http.request(path + "/UiPath.Server.Configuration.OData.StopJob", method="POST", headers=headers, body={"strategy": "SoftStop"})
    check(http.request(path, headers=headers)["State"] == "Stopped", "StopJob did not persist its transition.")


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
            "asset_encryption_enabled": False, "catalog": {"message_url": catalog + "/api/messagebus",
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
        check(entity_sets == {entry["name"] for entry in directory["value"]} == {"Assets", "Jobs", "QueueDefinitions", "QueueItems", "Queues", "Releases"},
              "OData discovery must describe the ported resources.")
        check(http.token(issuer, CLIENT, "incorrect-fixture-secret", "OR.Jobs.Read", status=400) == {"error": "invalid_client"}, "Issuer accepted incorrect credentials.")
        check(http.token(issuer, CLIENT, SECRET, "MB.Subscriber.ResourceCatalog", status=400) == {"error": "invalid_scope"}, "Public app was permitted the message publisher scope.")
        publisher = http.token(issuer, PUBLISHER, PUBLISHER_SECRET, "MB.Subscriber.ResourceCatalog")["access_token"]
        provision_folders(http, catalog, publisher)
        http.request(app + "/odata/Jobs", headers={"Authorization": "Bearer " + publisher, "X-UIPATH-OrganizationUnitId": "1"}, status=401)
        issued = http.token(issuer, CLIENT, SECRET, "OR.Execution.Read OR.Jobs.Read OR.Jobs.Write OR.Queues.Read OR.Queues.Write OR.Assets.Read OR.Assets.Write RCS.FolderAuthorization")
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
        print("Verified tokens and introspection, releases, jobs, queues, shared assets and SQL outbox recovery across three native HTTPS services.")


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
