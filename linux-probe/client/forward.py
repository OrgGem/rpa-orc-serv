"""Forward the two localhost UiPath HTTPS ports to the Docker host. Requires Python 3.8+."""

import argparse
import asyncio
from contextlib import AsyncExitStack, suppress
from pathlib import Path
import ssl
import sys


PORTS = (18443, 18444)


async def check(host):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ca = Path(__file__).with_name("uipath-lab-ca.cer")
    context.load_verify_locations(cadata=ca.read_bytes())
    for port, path in zip(PORTS, ("/api/status", "/identity/.well-known/openid-configuration")):
        reader, writer = await asyncio.wait_for(
            asyncio.open_connection(host, port, ssl=context, server_hostname="localhost"), 8
        )
        try:
            writer.write(f"GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n".encode("ascii"))
            await writer.drain()
            status = (await asyncio.wait_for(reader.readline(), 8)).decode("ascii").strip()
            if status.split()[1:2] != ["200"]:
                raise OSError(f"Port {port} returned {status!r}")
            print(f"localhost:{port}{path} via {host} - TLS verified, {status}", flush=True)
        finally:
            writer.close()
            with suppress(OSError):
                await writer.wait_closed()


async def copy_stream(reader, writer):
    while True:
        data = await reader.read(65536)
        if not data:
            if writer.can_write_eof():
                writer.write_eof()
            return
        writer.write(data)
        await writer.drain()


async def forward(reader, writer, host, port):
    upstream = None
    tasks = []
    try:
        remote, upstream = await asyncio.wait_for(asyncio.open_connection(host, port), 8)
        tasks = [asyncio.create_task(copy_stream(reader, upstream)),
                 asyncio.create_task(copy_stream(remote, writer))]
        await asyncio.gather(*tasks)
    except (OSError, asyncio.TimeoutError) as error:
        print(f"{host}:{port} - {type(error).__name__}: {error}", file=sys.stderr, flush=True)
    finally:
        for task in tasks:
            task.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)
        for stream in (writer, upstream):
            if stream is not None:
                stream.close()
                with suppress(OSError):
                    await stream.wait_closed()


async def serve(host, ports=PORTS):
    # Binding both ports before serving prevents a partially working login flow.
    async with AsyncExitStack() as stack:
        servers = []
        for port in ports:
            async def on_connection(reader, writer, port=port):
                await forward(reader, writer, host, port)

            server = await asyncio.start_server(on_connection, "127.0.0.1", port, start_serving=False)
            servers.append(await stack.enter_async_context(server))
        for server in servers:
            await server.start_serving()
        print(f"Forwarding localhost ports {', '.join(map(str, ports))} to {host}", flush=True)
        await asyncio.gather(*(server.serve_forever() for server in servers))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", help="LAN address or hostname of the Docker host")
    parser.add_argument("--port", type=int, choices=range(1, 65536), metavar="PORT",
                        help="Forward one localhost port to the same port on the proxy")
    parser.add_argument("--check", action="store_true", help="Check both remote ports, TLS and HTTP, then exit")
    args = parser.parse_args()
    try:
        asyncio.run(check(args.host) if args.check else serve(args.host, [args.port] if args.port else PORTS))
    except KeyboardInterrupt:
        pass
    except (OSError, asyncio.TimeoutError) as error:
        operation = "Remote check failed" if args.check else "Could not start localhost forwarding"
        sys.exit(f"{operation}: {type(error).__name__}: {error}")
