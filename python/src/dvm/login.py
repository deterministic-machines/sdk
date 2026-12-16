import os
import socket
import webbrowser
from collections.abc import Callable
from pathlib import Path

from dvm import _dvm
from dvm.blocking import _run
from dvm.connection import DEFAULT_API_URL, call
from dvm.credentials import save_key


def login(
    api_url: str | None = None,
    *,
    open_browser: bool = True,
    say: Callable[[str], None] = lambda line: print(line, flush=True),
) -> Path:
    url = (api_url or os.environ.get("DVM_API_URL") or DEFAULT_API_URL).rstrip("/")
    terminal = _dvm.open(url, None)
    started = _run(call(terminal.start_login, socket.gethostname()))
    say(f"Approve this login in your browser: {started['approve_url']}")
    say(f"The page shows the code {started['code']}.")
    if open_browser:
        webbrowser.open(started["approve_url"])
    created = _run(call(terminal.collect_login, started["collect_token"]))
    key = created["secret"]
    me = _run(call(_dvm.open(url, key).me))
    path = save_key(url, key)
    say(f"Logged in to {url} as {me['login']}, with the key {created['key']['name']}.")
    say(f"It's saved in {path}.")
    return path
