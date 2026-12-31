import asyncio
import contextlib
import json
from types import SimpleNamespace

import pytest

from dvm import AsyncClient, AuthenticationError, ConflictError


def test_native_client_preserves_bytes_refusals_and_live_events():
    seen = []

    async def controller(reader, writer):
        headers = await reader.readuntil(b"\r\n\r\n")
        path = headers.split()[1]
        seen.append((path, b"authorization: bearer dvm_test" in headers.lower()))
        if path == b"/api/events?output=7":
            writer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
            writer.write(b': heartbeat\n\ndata: {"kind":"ready"}\n\n')
        elif path == b"/api/sandboxes/7/output?offset=23&stderr_offset=2":
            writer.write(b'HTTP/1.1 200 OK\r\n\r\n{"stdout":2,"stderr":1,"cut":true,"more":true,"bytes":3}\n\x00\xff\n')
        elif path == b"/api/sandboxes/7/files/1/download":
            writer.write(b"HTTP/1.1 200 OK\r\n\r\n\x00\xff\n")
        else:
            writer.write(b'HTTP/1.1 409 Conflict\r\n\r\n{"message":"gone","stop_error":"not_held"}')
        await writer.drain()
        writer.close()

    async def check():
        async with await asyncio.start_server(controller, "127.0.0.1", 0) as server:
            port = server.sockets[0].getsockname()[1]
            client = AsyncClient(api_url=f"http://127.0.0.1:{port}", api_key="dvm_test")
            assert await client.file_contents(7, None, 1) == b"\x00\xff\n"
            page = await client.sandbox_output_after(7, 23, 2)
            assert (page.stdout, page.stderr) == (b"\x00\xff", b"\n")
            with pytest.raises(ConflictError) as refusal:
                await client.file_contents(7, 2, 1)
            assert refusal.value.stop_error == "not_held"
            async with contextlib.aclosing(client.events(7)) as stream:
                assert await anext(stream) == {"kind": "ready"}
            assert seen == [
                (b"/api/sandboxes/7/files/1/download", True),
                (b"/api/sandboxes/7/output?offset=23&stderr_offset=2", True),
                (b"/api/sandboxes/7/inspection/stops/2/files/1/download", True),
                (b"/api/events?output=7", True),
            ]

    asyncio.run(check())


def test_events_go_on_past_a_broken_connection_and_end_at_a_refusal():
    told = iter(
        [
            {"kind": "ready"},
            {"network": True, "message": "event stream closed"},
            {"status": 502, "message": "Bad Gateway"},
            {"kind": "ready"},
            {"status": 401, "message": "revoked"},
        ]
    )

    async def next_event(_):
        event = next(told)
        if "kind" not in event:
            raise RuntimeError(json.dumps(event))
        return event

    async def open_events(_):
        return SimpleNamespace(next=next_event)

    async def check():
        client = AsyncClient(api_url="http://127.0.0.1", api_key="dvm_test")
        client._client = SimpleNamespace(events=open_events)
        stream = client.events()
        assert [await anext(stream), await anext(stream)] == [{"kind": "ready"}] * 2
        with pytest.raises(AuthenticationError):
            await anext(stream)

    asyncio.run(check())


def test_a_films_header_is_asked_alone_and_its_frame_kept_as_answered():
    seen = []
    part = {
        "film": {
            "run": 9,
            "screen": None,
            "state": {"kind": "complete"},
            "format": 1,
            "length": 3,
        },
        "offset": 0,
    }
    frame = json.dumps({**part, "bytes": 3}).encode() + b"\nold"

    async def controller(reader, writer):
        headers = await reader.readuntil(b"\r\n\r\n")
        seen.append(headers.split()[1])
        writer.write(b"HTTP/1.1 200 OK\r\nContent-Length: %d\r\n\r\n" % len(frame) + frame)
        await writer.drain()
        writer.close()

    async def check():
        async with await asyncio.start_server(controller, "127.0.0.1", 0) as server:
            port = server.sockets[0].getsockname()[1]
            client = AsyncClient(api_url=f"http://127.0.0.1:{port}", api_key="dvm_test")
            assert await client.film_header(7) == (part, b"old")
            assert seen == [b"/api/sandboxes/7/film?header=true"]

    asyncio.run(check())


def test_a_calls_output_is_asked_by_its_id_given_by_name_or_position():
    seen = []
    output = {"stdout": "AP8K", "stderr": "ZXJy", "truncated": True}
    answer = json.dumps(output).encode()

    async def controller(reader, writer):
        headers = await reader.readuntil(b"\r\n\r\n")
        seen.append(headers.split()[1])
        writer.write(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: %d\r\n\r\n" % len(answer) + answer)
        await writer.drain()
        writer.close()

    async def check():
        async with await asyncio.start_server(controller, "127.0.0.1", 0) as server:
            port = server.sockets[0].getsockname()[1]
            client = AsyncClient(api_url=f"http://127.0.0.1:{port}", api_key="dvm_test")
            assert await client.call_output(7, call=3) == output
            assert await client.call_output(7, 4) == output
            assert seen == [
                b"/api/sandboxes/7/calls/3/output",
                b"/api/sandboxes/7/calls/4/output",
            ]

    asyncio.run(check())
