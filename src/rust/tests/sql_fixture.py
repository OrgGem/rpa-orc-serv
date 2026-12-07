"""Create a disposable schema-only SQL Server reference for the port's integration tests."""

import argparse
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import uuid


def sql(container, database, batch):
    # SQLCMDPASSWORD stays inside the SQL container. Batches (including generated
    # fixture credentials) reach sqlcmd on stdin, never on its command line.
    shell = ('export SQLCMDPASSWORD="$MSSQL_SA_PASSWORD"\n'
             'exec /opt/mssql-tools18/bin/sqlcmd -S localhost -U sa -C -b -r1 -d "$1" -W -h -1')
    result = subprocess.run(
        ["docker", "exec", "-i", container, "sh", "-c", shell, "sqlcmd", database],
        input="SET NOCOUNT ON;\n" + batch + "\nGO\n", text=True, capture_output=True,
    )
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or result.stdout.strip() or "sqlcmd failed")
    return result.stdout.strip()


def quote_identifier(name):
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", name):
        raise ValueError("SQL identifier must be alphanumeric")
    return "[" + name + "]"


def create(directory, source, container, port):
    quote_identifier(source)
    path = directory / "fixture.json"
    if path.exists():
        raise ValueError("A fixture already exists in this directory")
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    db = "Rust234Test_" + uuid.uuid4().hex
    ident = quote_identifier(db)
    password = "Aa1!" + secrets.token_hex(32)
    marker = uuid.uuid4().hex
    sql(container, "master", f"DBCC CLONEDATABASE ('{source}', '{db}') WITH NO_STATISTICS, NO_QUERYSTORE;")
    try:
        sql(container, "master", f"ALTER DATABASE {ident} SET READ_WRITE;")
        sql(container, db, f"EXEC sys.sp_addextendedproperty @name=N'RustPortTestOwner', @value=N'{marker}';")
        sql(container, "master", f"CREATE LOGIN {ident} WITH PASSWORD=N'{password}', DEFAULT_DATABASE={ident};")
        sql(container, db, f"CREATE USER {ident} FOR LOGIN {ident}; ALTER ROLE db_datareader ADD MEMBER {ident}; ALTER ROLE db_datawriter ADD MEMBER {ident};")
        settings = {"database": db, "marker": marker, "container": container, "source": source,
                    "connection": f"server=tcp:127.0.0.1,{port};database={db};user={db};password={password};encrypt=true;TrustServerCertificate=true"}
        with open(path, "x", encoding="utf-8", opener=private_file) as destination:
            json.dump(settings, destination)
    except BaseException:
        # The random database was created successfully by this invocation alone.
        sql(container, "master", f"DROP DATABASE {ident}; IF SUSER_ID(N'{db}') IS NOT NULL DROP LOGIN {ident};")
        raise
    print(f"Created empty schema clone {db} from {source}.")


def private_file(path, flags):
    return os.open(path, flags, 0o600)


def load(directory):
    return json.loads((directory / "fixture.json").read_text(encoding="utf-8"))


def remove(directory):
    f = load(directory)
    db, marker, container = f["database"], f["marker"], f["container"]
    if not re.fullmatch(r"Rust234Test_[0-9a-f]{32}", db) or not re.fullmatch(r"[0-9a-f]{32}", marker):
        raise ValueError("Invalid fixture identity")
    actual = sql(container, db, "SELECT CONVERT(nvarchar(64),value) FROM sys.extended_properties WHERE class=0 AND name=N'RustPortTestOwner';")
    if actual != marker:
        raise ValueError("Fixture ownership marker did not match")
    ident = quote_identifier(db)
    sql(container, "master", f"ALTER DATABASE {ident} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE {ident}; DROP LOGIN {ident};")
    (directory / "fixture.json").unlink()
    print(f"Removed private fixture {db}.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["create", "remove"])
    parser.add_argument("directory", type=Path, help="Private temporary directory outside the checkout")
    parser.add_argument("--source", default="UiPath")
    parser.add_argument("--container", default="mssql-mssql-1")
    parser.add_argument("--port", default=1433, type=int)
    args = parser.parse_args()
    if args.directory.resolve().is_relative_to(Path(__file__).resolve().parents[1]):
        sys.exit("Use a private temporary directory outside src/rust.")
    if args.action == "create":
        create(args.directory, args.source, args.container, args.port)
    else:
        remove(args.directory)
