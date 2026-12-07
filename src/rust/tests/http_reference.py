"""Record public Orchestrator responses twice and replay them against the Rust binary.

python tests/http_reference.py https://localhost:18443 http://127.0.0.1:18080
Both application instances are already running. No bearer, cookie, or SQL credentials are used.
"""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import ssl
import subprocess
import sys
import tempfile
from urllib.error import HTTPError
from urllib.request import build_opener, HTTPRedirectHandler, HTTPSHandler, ProxyHandler, Request


CASES = {
    "/api/status": "readiness",
    "/api/Status/Get": "readiness-alias",
    "/api/status/version": "version",
    "/odata/Jobs": "jobs-require-login",
    "/odata/Jobs(1)": "job-requires-login",
    "/odata/Assets": "assets-require-login",
    "/odata/Assets(1)": "asset-requires-login",
    "/odata/Assets/UiPath.Server.Configuration.OData.GetFiltered": "filtered-assets-require-login",
    "/odata/Assets/UiPath.Server.Configuration.OData.GetFoldersForAsset(id=1)": "asset-folders-require-login",
    "/odata/Releases": "releases-require-login",
    "/odata/Releases(1)": "release-requires-login",
    "/odata/QueueDefinitions": "queue-definitions-require-login",
    "/odata/QueueDefinitions(1)": "queue-definition-requires-login",
    "/odata/QueueItems": "queue-items-require-login",
    "/odata/QueueItems(1)": "queue-item-requires-login",
    "/api/Stats/GetJobsStats": "stats-require-login",
}


def http_opener():
    context = ssl.create_default_context()
    if ca := os.environ.get("UIPATH_REFERENCE_CA"):
        context.load_verify_locations(cafile=ca)

    class NoRedirect(HTTPRedirectHandler):
        def redirect_request(self, *args):
            return None

    return build_opener(HTTPSHandler(context=context), ProxyHandler({}), NoRedirect())


def relay(upstream, authority):
    opener = http_opener()
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path not in CASES:
                self.send_error(404)
                return
            request = Request(upstream.rstrip("/") + self.path, headers={"Accept": "application/json"})
            try:
                result = opener.open(request, timeout=12)
            except HTTPError as exc:
                result = exc
            with result:
                body = result.read()
                self.send_response_only(result.status)
                for key in ("Content-Type", "WWW-Authenticate"):
                    value = result.headers.get(key)
                    if value:
                        if key == "WWW-Authenticate" and authority and value == f'Bearer realm="{authority}"':
                            value = 'Bearer realm="<configured-identity-authority>"'
                        self.send_header(key, value)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        def log_message(self, *args):
            pass

    ThreadingHTTPServer(("127.0.0.1", int(os.environ["PORT"])), Handler).serve_forever()


def compare(reference, candidate, reference_authority=None, candidate_authority=None):
    with tempfile.TemporaryDirectory(prefix="rust-23-4-reference-") as work:
        root = Path(work)
        shutil.copy(__file__, root / "relay.py")
        requests = [{"name": name, "path": path, "method": "GET"} for path, name in CASES.items()]
        inputs = root / "requests.jsonl"
        inputs.write_text("".join(json.dumps(r) + "\n" for r in requests), encoding="utf-8")
        exe = Path(sys.executable).as_posix()
        original_env = {**os.environ, "REFERENCE_RELAY_UPSTREAM": reference, "REFERENCE_REALM": reference_authority or ""}
        native_env = {**os.environ, "REFERENCE_RELAY_UPSTREAM": candidate, "REFERENCE_REALM": candidate_authority or ""}
        subprocess.run(["rust-anything", "app", "record", ".", "--http", "--no-traps",
                        "--inputs", "requests.jsonl", "--normalize", "key-order",
                        "--timeout", "45", "--", exe, "relay.py", "--relay"], cwd=root, env=original_env, check=True)
        command = f'"{exe}" relay.py --relay'
        replay = subprocess.run(["rust-anything", "app", "replay", ".", "--build", command, "--timeout", "45"],
                                cwd=root, env=native_env)
        if replay.returncode:
            report = root / "rust" / "app-cases" / "replay-report.md"
            if report.is_file():
                print(report.read_text(encoding="utf-8"))
            replay.check_returncode()
    compare_model(reference, candidate)


def compare_model(reference, candidate):
    from odata_model import ENTITIES, native_model

    opener = http_opener()

    def read(base, path):
        request = Request(base.rstrip("/") + path, headers={"Accept": "application/json"})
        with opener.open(request, timeout=12) as response:
            return json.load(response)

    model_path = "/odata/$metadata"
    if read(candidate, model_path) != native_model(read(reference, model_path)):
        raise ValueError("The native OData schema differs from the 23.4 metadata for the ported operations.")
    original = read(reference, "/odata")
    for prefix in ("/odata", "/odata/"):
        actual = read(candidate, prefix)
        expected = [row for row in original["value"] if row["name"] in ENTITIES]
        if actual["value"] != expected or actual["@odata.context"] != candidate.rstrip("/") + model_path:
            raise ValueError("The native OData directory differs from the 23.4 service document.")
    print("Verified native OData service documents and JSON CSDL against the reference.")


if __name__ == "__main__":
    if len(sys.argv) == 2 and sys.argv[1] == "--relay":
        relay(os.environ["REFERENCE_RELAY_UPSTREAM"], os.environ.get("REFERENCE_REALM"))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("reference", help="Trusted UiPath Orchestrator 23.4 base URL")
        parser.add_argument("candidate", help="Base URL of the running Rust Orchestrator")
        parser.add_argument("--reference-authority", help="Expected Identity authority advertised by the 23.4 host")
        parser.add_argument("--candidate-authority", help="Expected Identity authority advertised by the Rust host")
        args = parser.parse_args()
        if bool(args.reference_authority) != bool(args.candidate_authority):
            parser.error("Specify both authorities when comparing two deployments with different issuers.")
        compare(args.reference, args.candidate, args.reference_authority, args.candidate_authority)
