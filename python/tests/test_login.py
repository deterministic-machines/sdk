import stat

import pytest

from dvm import AsyncClient, DvmError
from dvm.credentials import save_key, saved_key


def test_keys_are_scoped_to_each_service_and_the_file_is_private(tmp_path, monkeypatch):
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path))
    monkeypatch.delenv("DVM_API_KEY", raising=False)
    url = "http://dvm.test"
    with pytest.raises(DvmError, match="no API key"):
        AsyncClient(api_url=url)
    path = save_key(url + "/", "dvm_a")
    save_key("http://other.test", "dvm_b")
    assert stat.S_IMODE(path.stat().st_mode) == 0o600
    assert saved_key(url) == "dvm_a"
    assert saved_key("http://other.test") == "dvm_b"
    path.write_text("not json")
    with pytest.raises(DvmError, match="delete it, and log in again"):
        AsyncClient(api_url=url)
    AsyncClient(api_url=url, api_key="explicit")
    monkeypatch.setenv("DVM_API_KEY", "env")
    AsyncClient(api_url=url)
