"""Reading GET /api/sandboxes/{id}/output's answer by hand: one frame, a
JSON header ending in LF, then stdout's bytes, then stderr's. Needs no
platform: it reads the example answer below."""

import json


# docs:start decode
def decode_output(body: bytes) -> tuple[dict, bytes, bytes]:
    line_end = body.index(b"\n")
    header = json.loads(body[:line_end])
    payload = body[line_end + 1 :]
    if len(payload) != header.get("bytes", 0):
        raise ValueError("the frame's payload isn't the length its header counts")
    stdout, stderr = payload[: header["stdout"]], payload[header["stdout"] :]
    return header, stdout, stderr
# docs:end decode


if __name__ == "__main__":
    # docs:start example
    body = b'{"stdout":2,"stderr":4,"more":false,"cut":false,"bytes":6}\nhioops'
    header, stdout, stderr = decode_output(body)
    assert (stdout, stderr) == (b"hi", b"oops")
    assert header["more"] is False and header["cut"] is False
    # docs:end example
    print(header)
