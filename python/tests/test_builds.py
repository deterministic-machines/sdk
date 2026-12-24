import asyncio
import json
from urllib.parse import parse_qs, urlsplit

from dvm import AsyncClient


def test_a_build_is_sent_with_its_source_and_its_log_read_as_bytes():
    seen = []

    async def controller(reader, writer):
        headers = (await reader.readuntil(b"\r\n\r\n")).decode().lower().split("\r\n")
        length = next((line.split(": ")[1] for line in headers if line.startswith("content-length")), 0)
        method, target, _ = headers[0].split()
        url = urlsplit(target)
        seen.append((method, url.path, parse_qs(url.query), await reader.readexactly(int(length))))
        body = b'{"more":false,"bytes":3}\n\x00\xff\n' if url.path.endswith("/log") else json.dumps(made).encode()
        writer.write(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: %d\r\n\r\n" % len(body) + body)
        await writer.drain()
        writer.close()

    new = {
        "installable": ".#tool",
        "source": {"name": "tool", "commit": None, "commits": None, "dirty": False, "modified": 1},
        "cpus": 2,
        "memory_mib": 2048,
    }

    made = new | {
        "id": 7,
        "state": {"kind": "preparing"},
        "inputs": 3,
        "recording": None,
        "started_from": None,
        "derivation": None,
        "reused": None,
        "outputs": [],
        "earlier": None,
        "artifact": None,
        "created_at": 1,
        "ended_at": None,
        "version": 1,
    }

    async def check():
        async with await asyncio.start_server(controller, "127.0.0.1", 0) as server:
            port = server.sockets[0].getsockname()[1]
            client = AsyncClient(api_url=f"http://127.0.0.1:{port}", api_key="dvm_test")
            assert await client.build_log(7, 5) == ({"more": False}, b"\x00\xff\n")
            assert await client.create_build(new, b"\x1f\x8b") == made

    asyncio.run(check())
    (_, path, query, body) = seen[1]
    assert (path, json.loads(query["build"][0]), body) == ("/api/builds", new, b"\x1f\x8b")
    assert seen[0] == ("get", "/api/builds/7/log", {"offset": ["5"]}, b"")
