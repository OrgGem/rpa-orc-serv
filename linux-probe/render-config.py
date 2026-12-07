#!/usr/local/bin/python3.11
"""Build the four runtime configs from read-only lab inputs at container startup."""
import json
import os
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path


def set_xml(root, path, value):
    sections = {
        "appSettings": ("key", "value"),
        "secureAppSettings": ("key", "value"),
        "connectionStrings": ("name", "connectionString"),
    }
    if len(path) != 2 or path[0] not in sections:
        raise ValueError("expected an XML setting or connection string")
    section, name = path
    parent = root.find(section)
    if parent is None:
        parent = ET.SubElement(root, section)
    key, attr = sections[section]
    entry = next((item for item in parent.findall("add") if item.get(key) == name), None)
    if entry is None:
        entry = ET.SubElement(parent, "add", {key: name})
        if section == "connectionStrings":
            entry.set("providerName", "System.Data.SqlClient")
    entry.set(attr, value)


def set_json(node, path, value):
    for i, part in enumerate(path):
        last = i == len(path) - 1
        if isinstance(node, dict):
            key = next((k for k in node if k.casefold() == part.casefold()), part)
            if not last and key not in node:
                node[key] = [] if path[i + 1].isdecimal() else {}
        elif isinstance(node, list) and part.isdecimal():
            key = int(part)
            if key > len(node):
                raise ValueError("array index has a gap")
            if key == len(node):
                node.append(None if last else ([] if path[i + 1].isdecimal() else {}))
        else:
            raise ValueError("expected a config object or array")
        if last:
            node[key] = value
        else:
            node = node[key]


def endpoint(host, port):
    return "https://" + host + ("" if port == 443 else ":" + str(port))


def render(base, output, env):
    xml = ET.parse(base / "orchestrator.config")
    services = {name: json.loads((base / (name.lower() + ".json")).read_text("utf-8-sig"))
                for name in ("IDENTITY", "WEBHOOKS", "CATALOG")}
    host = env.get("UIPATH_PUBLIC_HOST", "localhost")
    if not re.fullmatch(r"[A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?", host):
        raise ValueError("invalid public hostname")
    orch_port = int(env.get("UIPATH_ORCH_PORT", "18443"))
    id_port = int(env.get("UIPATH_IDENTITY_PORT", "18444"))
    if len({orch_port, id_port, 18445, 18446}) != 4 or not all(0 < p < 65536 for p in (orch_port, id_port)):
        raise ValueError("invalid or conflicting listener ports")
    path = env.get("UIPATH_IDENTITY_PATH", "/identity")
    if not re.fullmatch(r"(?:/[A-Za-z0-9._~-]+)+", path):
        raise ValueError("invalid Identity path base")
    public = env.get("UIPATH_PUBLIC_PORT")
    if public and not 0 < int(public) < 65536:
        raise ValueError("invalid public port")
    if env.get("UIPATH_LOOPBACK_PROXY") and host == "localhost" and (not public
            or int(public) in (orch_port, id_port, 18445, 18446)):
        raise ValueError("invalid loopback proxy listener")
    orch_url = endpoint(host, int(public) if public else orch_port)
    id_url = endpoint(host, int(public) if public else id_port) + path
    set_xml(xml.getroot(), ["appSettings", "OrchestratorRootUrl"], orch_url)
    set_xml(xml.getroot(), ["appSettings", "IdentityServer.Integration.Authority"], id_url)
    for key, val in [(["OrchestratorUrl"], orch_url), (["IdentityServerAddress"], id_url), (["WebServer", "PathBase"], path)]:
        set_json(services["IDENTITY"], ["AppSettings"] + key, val)
    for section in ("S2S", "Delegation", "JWT"):
        set_json(services["CATALOG"], [section, "Authority"], id_url)
    if env.get("UIPATH_MOUNTED_SIGNER") == "true":
        signer = Path("/run/uipath-lab")
        set_json(services["IDENTITY"], ["AppSettings", "SigningCredentialSettings", "FileLocation", "SigningCredential"],
                 {"FilePath": str(signer / "tls.pfx"), "Password": (signer / "pfx-password").read_text().rstrip("\r\n")})
    cs = env.get("UIPATH_SQL_CONNECTION_STRING")
    if cs:
        for name in ("Default", "TestAutomation", "UpdateServer"):
            set_xml(xml.getroot(), ["connectionStrings", name], cs)
        for service in ("IDENTITY", "CATALOG"):
            set_json(services[service], ["ConnectionStrings", "DefaultConnection"], cs)
        set_json(services["WEBHOOKS"], ["OrchestratorSqlClientSettings", "ConnectionString"], cs)
        set_json(services["WEBHOOKS"], ["LedgerConfiguration", "Subscribers", "0", "ConnectionString"], cs)
    for name, raw in sorted(env.items()):
        service, sep, key = name.partition("__")
        if not sep or service not in ("ORCH", *services):
            continue
        try:
            parts = [p.replace("_DOT_", ".") for p in key.split("__")]
            if not all(parts):
                raise ValueError()
            if service == "ORCH":
                set_xml(xml.getroot(), parts, raw)
            else:
                value = json.loads(raw[5:]) if raw.startswith("json:") else raw
                set_json(services[service], parts, value)
        except (ValueError, TypeError):
            raise ValueError("invalid setting " + name) from None
    xml.write(output / "orchestrator.config", encoding="utf-8", xml_declaration=True)
    for name, data in services.items():
        (output / (name.lower() + ".json")).write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        render(Path("/run/uipath-base"), Path("/run/uipath-runtime"), os.environ)
    except (OSError, ValueError, ET.ParseError) as error:
        # Parser errors can contain parts of secret values. Only report our setting names.
        msg = str(error)
        print("UiPath config error: " + (msg if msg.startswith("invalid setting ") else type(error).__name__),
              file=sys.stderr)
        sys.exit(2)
