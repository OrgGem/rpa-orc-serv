"""Build a private Linux startup probe from the managed assets of an installed UiPath 2023.4 server."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import urllib.request
import zipfile


SERVICES = {
    "orchestrator": (".", "UiPath.Orchestrator"),
    "identity": ("Identity", "UiPath.IdentityServer.Web"),
    "webhooks": ("Webhooks", "WebhookService.Api"),
    "catalog": ("ResourceCatalog", "UiPath.ResourceCatalogService.Web.Api"),
}
TARGET = ".NETCoreApp,Version=v6.0"
# SHA-256 of the signed NuGet archives used for the Unix SQL providers in 23.4.0.
SQL_PACKAGES = {
    "Microsoft.Data.SqlClient/3.1.1": "bc85d390be3769927e1c918fc5329b6809b8d2003cca90809738f79665bc62b2",
    "Microsoft.Data.SqlClient/4.0.2": "391cf42082fb47d11104821654b001bdae58a576ea94315ba0c55bd6d4c8a488",
    "Microsoft.Data.SqlClient/5.1.0": "3b70606f2c23c6ef3a99e00c9a401d75f39a8404e0cc99f6f76dab1675f61578",
    "System.Data.SqlClient/4.8.3": "06203a08e4deb012e9529f07b77b0dd15965caf46cbb2132ead9fa5715519d52",
    "System.Data.SqlClient/4.8.5": "4aa47738d8859ef18b196c41e59cb426a4bf89c21b49ecd531de1127add5e59d",
}
FIXTURES = {
    "orchestrator": ["nlog.config.json", "UiPath.Orchestrator.dll.config"],
    "identity": ["appsettings.json", "appsettings.onprem.json"],
    "webhooks": ["appsettings.json"],
    "catalog": ["appsettings.json"],
}
WEB_ROOTS = {"orchestrator": ("wwwroot",), "identity": ("wwwroot", "wwwrootmanagement")}
PUBLIC_EXTENSIONS = {
    ".js", ".css", ".html", ".json", ".png", ".svg", ".ico", ".woff", ".woff2", ".ttf", ".eot", ".txt",
}


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def write_json(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")


def copy_unix_provider(package, asset, destination, cache):
    name, version = package.lower().split("/")
    filename = f"{name}.{version}.nupkg"
    archive = cache / filename
    expected = SQL_PACKAGES[package]
    if not archive.is_file() or hashlib.sha256(archive.read_bytes()).hexdigest() != expected:
        url = f"https://api.nuget.org/v3-flatcontainer/{name}/{version}/{filename}"
        with tempfile.NamedTemporaryFile(dir=cache, delete=False) as file:
            pending = Path(file.name)
        try:
            with urllib.request.urlopen(url, timeout=90) as response, pending.open("wb") as output:
                shutil.copyfileobj(response, output)
            if hashlib.sha256(pending.read_bytes()).hexdigest() != expected:
                raise ValueError(f"Invalid NuGet archive for {package}")
            pending.replace(archive)
        finally:
            pending.unlink(missing_ok=True)
    with zipfile.ZipFile(archive) as data:
        unix_asset = asset.replace("runtimes/win/", "runtimes/unix/", 1)
        destination.write_bytes(data.read(unix_asset))


def prepare_service(source, dest, app, cache):
    original = read_json(source / f"{app}.deps.json")
    rid = original["runtimeTarget"]["name"]
    if rid != TARGET + "/win-x64":
        raise ValueError(f"{app}: unsupported installed target {rid}")
    packages = original["targets"][rid]
    dest.mkdir(parents=True)
    selected = {}
    libraries = {}
    for package, assets in packages.items():
        if package.lower().startswith("runtimepack."):
            continue
        entries = {}
        for asset, metadata in assets.get("runtime", {}).items():
            filename = Path(asset).name
            if not filename.lower().endswith(".dll"):
                continue
            src = source / filename
            if not src.is_file() or (dest / filename).exists():
                raise ValueError(f"{app}: missing or duplicate runtime asset {filename}")
            if filename in ("System.Data.SqlClient.dll", "Microsoft.Data.SqlClient.dll"):
                if package not in SQL_PACKAGES or not asset.startswith("runtimes/win/"):
                    raise ValueError(f"Unsupported SQL provider {package}: {asset}")
                copy_unix_provider(package, asset, dest / filename, cache)
            else:
                shutil.copyfile(src, dest / filename)
            entries[filename] = metadata
        if entries:
            selected[package] = {"runtime": entries}
            libraries[package] = original["libraries"][package]
    if not (dest / f"{app}.dll").is_file():
        raise ValueError(f"Missing entry assembly for {app}")
    for package in selected:
        deps = {name: version for name, version in packages[package].get("dependencies", {}).items()
                if f"{name}/{version}" in selected}
        if deps:
            selected[package]["dependencies"] = deps
    write_json(dest / f"{app}.deps.json", {
        "runtimeTarget": {"name": TARGET, "signature": ""},
        "targets": {TARGET: selected}, "libraries": libraries,
    })
    write_json(dest / f"{app}.runtimeconfig.json", {"runtimeOptions": {
        "tfm": "net6.0", "framework": {"name": "Microsoft.AspNetCore.App", "version": "6.0.36"},
    }})
    print(f"{app}: {len(list(dest.glob('*.dll')))} runtime DLLs", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=Path(r"C:\Program Files (x86)\UiPath\Orchestrator"))
    parser.add_argument("--check", action="store_true", help="Prepare and check build inputs without Docker")
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    cache = Path(tempfile.gettempdir()) / "uipath-probe-nuget"
    cache.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="uipath-linux-probe-") as temp:
        context = Path(temp)
        for service, (folder, app) in SERVICES.items():
            dest = context / "apps" / service
            prepare_service(args.source / folder, dest, app, cache)
            for name in FIXTURES[service]:
                shutil.copyfile(here / "fixtures" / service / name, dest / name)
            for directory in WEB_ROOTS.get(service, ()):
                web_root = args.source / folder / directory
                for path in web_root.rglob("*"):
                    if path.is_file() and path.suffix.lower() in PUBLIC_EXTENSIONS:
                        target = dest / directory / path.relative_to(web_root)
                        target.parent.mkdir(parents=True, exist_ok=True)
                        shutil.copyfile(path, target)
            if service == "webhooks":
                shutil.copyfile(args.source / folder / "WebhookService.xml", dest / "WebhookService.xml")
        shutil.copyfile(here / "Dockerfile", context / "Dockerfile")
        (context / "forward.py").write_bytes((here / "client/forward.py").read_bytes().replace(b"\r\n", b"\n"))
        for script in ("start.sh", "smoke.sh", "suite.sh", "health.sh", "render-config.py",
                       "issue-lab-cert.sh", "init-alb.py"):
            (context / script).write_bytes((here / script).read_bytes().replace(b"\r\n", b"\n"))
        if not args.check:
            for stage, tag in (
                ("probe", "local/uipath-orchestrator-probe:23.4.0"),
                ("lab", "local/uipath-orchestrator:23.4.0-linux-lab"),
            ):
                subprocess.run(["docker", "build", "--platform", "linux/amd64", "--target", stage,
                                "-t", tag, str(context)], check=True)


if __name__ == "__main__":
    main()
