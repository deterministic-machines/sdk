import json
from pathlib import Path

import pytest

from dvm import Film, LiveScreen, decode_stop_screen, desktop_request, encode_desktop_input


def test_desktop_input():
    assert desktop_request()["stdin"] is True
    assert encode_desktop_input({"kind": "move", "x": 3, "y": 4}) == b"move 3 4\n"
    assert encode_desktop_input({"kind": "button", "button": 2, "down": False}) == b"release 3\n"
    assert encode_desktop_input({"kind": "key", "code": "KeyA", "down": True}) == b"key-down KeyA\n"
    with pytest.raises(ValueError):
        encode_desktop_input({"kind": "key", "code": "KeyA\npress 1", "down": False})


def test_desktop_pictures():
    path = Path(__file__).with_name("desktop.film")
    data = path.read_bytes()
    header, compressed = data.split(b"\n", 1)
    film = Film()
    film.push(data[:3])
    assert len(film) == 0
    film.push(data[3:], film.read)
    assert len(film) == 1
    assert film.frame_at(1234566) is None
    frame = film.frame_at(1234567)
    assert (frame.index, frame.event, frame.recording_ns) == (0, 42, 1234567)
    held = decode_stop_screen(compressed, json.loads(header)["size"])
    for picture in (held, LiveScreen().apply(data), frame.picture):
        assert (picture.width, picture.height) == (2, 1)
        assert picture.rgba == bytes((1, 2, 3, 255, 50, 100, 200, 255))
    with pytest.raises(ValueError):
        LiveScreen().apply(data[:-1])
