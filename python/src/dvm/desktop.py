"""Input for a running desktop."""

import json

from dvm import _dvm


def encode_desktop_input(event: dict) -> bytes:
    """Encode a move, button, key or wheel event for the desktop command's stdin.

    Coordinates are screen pixels. Button numbers are 0, 1 and 2 for left,
    middle and right. Keys use physical codes like KeyA. A wheel event has
    whole x and y notch counts, positive for right and down.
    """
    return _dvm.encode_desktop_input(json.dumps(event))
