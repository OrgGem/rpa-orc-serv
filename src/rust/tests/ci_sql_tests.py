"""Run the SQL-dependent Rust tests on an empty, disposable SQL Server 2022."""

import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time

import e2e
import sql_fixture


# SQL Server 2022 Linux image used to validate the 23.4 fixture.
IMAGE = "mcr.microsoft.com/mssql/server@sha256:11927f5edc5122658e90b3a80ee36e8aef779310bf771415c1d89271859c73fd"


def wait_for_sql(container):
    deadline = time.monotonic() + 120
    while True:
        try:
            sql_fixture.sql(container, "master", "SELECT 1;")
            return
        except RuntimeError:
            running = subprocess.check_output(
                ["docker", "inspect", "--format", "{{.State.Running}}", container], text=True
            ).strip()
            if running != "true" or time.monotonic() >= deadline:
                raise
            time.sleep(2)


def main():
    container = subprocess.check_output(
        ["docker", "run", "-d", "-e", "ACCEPT_EULA=Y", "-e", "MSSQL_PID=Developer",
         "-e", "MSSQL_SA_PASSWORD", "-p", "127.0.0.1::1433", IMAGE],
        env={**os.environ, "MSSQL_SA_PASSWORD": "Aa1!" + secrets.token_hex(24)},
        text=True,
    ).strip()
    try:
        wait_for_sql(container)
        address = subprocess.check_output(["docker", "port", container, "1433/tcp"], text=True)
        port = int(address.strip().rsplit(":", 1)[1])
        source = "Rust234CiSchema"
        sql_fixture.sql(container, "master", f"CREATE DATABASE [{source}];")
        schema = Path(__file__).with_name("schema-23.4-ci.sql").read_text(encoding="utf-8")
        sql_fixture.sql(container, source, schema)
        with tempfile.TemporaryDirectory(prefix="rust234-ci-") as temp:
            directory = Path(temp)
            fixture_dir = directory / "orchestrator"
            sql_fixture.create(fixture_dir, source, container, port)
            try:
                fixture = sql_fixture.load(fixture_dir)
                e2e.seed_fixture(fixture)
                e2e.run_rust_tests(fixture, directory, port, ignored_only=True)
            finally:
                sql_fixture.remove(fixture_dir)
    finally:
        subprocess.run(["docker", "rm", "-f", "-v", container], check=True)


if __name__ == "__main__":
    main()
