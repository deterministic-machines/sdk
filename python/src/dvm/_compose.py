"""Normalize Harbor's prebuilt service definitions without calling a Docker daemon."""

from __future__ import annotations

import re
import shlex
from pathlib import Path
from typing import Any

import yaml

_NAMES = ("docker-compose.yaml", "docker-compose.yml", "compose.yaml", "compose.yml")
_SERVICE_KEYS = {
    "image", "command", "entrypoint", "user", "working_dir", "hostname", "network_mode",
    "depends_on", "expose", "shm_size", "environment", "healthcheck",
}
_CHECK_KEYS = {"test", "disable", "interval", "timeout", "start_period", "start_interval", "retries"}


class _ProjectLoader(yaml.SafeLoader):
    def construct_mapping(self, node, deep=False):
        if isinstance(node, yaml.MappingNode):
            seen = set()
            for key, _ in node.value:
                if isinstance(key, yaml.ScalarNode):
                    if key.value in seen:
                        raise ValueError(f"duplicate Compose key {key.value!r}")
                    seen.add(key.value)
        return super().construct_mapping(node, deep=deep)


def project_paths(directory: Path, overlays: list[Path]) -> list[Path]:
    files = [directory / name for name in _NAMES if (directory / name).exists()]
    if len(files) > 1:
        raise ValueError("dvm.run needs one unambiguous Compose file in the environment")
    return [*files, *overlays]


def _mapping(value: Any, what: str, keys: set[str] | None = None) -> dict:
    if not isinstance(value, dict) or not all(isinstance(k, str) for k in value):
        raise ValueError(f"Compose {what} must be a mapping with string keys")
    if keys is not None and (unknown := value.keys() - keys):
        raise ValueError(f"unsupported Compose {what} fields: {', '.join(sorted(unknown))}")
    return value


def _environment(value: Any) -> dict[str, str]:
    if isinstance(value, list):
        result = {}
        for item in value:
            if not isinstance(item, str) or "=" not in item:
                raise ValueError("Compose environment entries must supply NAME=value")
            name, text = item.split("=", 1)
            result[name] = text
        return result
    pairs = _mapping(value, "environment")
    if not all(isinstance(item, (str, int, float)) for item in pairs.values()):
        raise ValueError("Compose environment variables must have explicit scalar values")
    return {k: str(v).lower() if isinstance(v, bool) else str(v) for k, v in pairs.items()}


def _dependencies(value: Any) -> dict[str, dict]:
    if isinstance(value, list) and all(isinstance(name, str) for name in value):
        value = dict.fromkeys(value, {})
    return {
        name: {"condition": "service_started", "required": True,
               **_mapping(options, "dependency", {"condition", "required"})}
        for name, options in _mapping(value, "depends_on").items()
    }


def _shm_bytes(size: Any) -> str:
    match = re.fullmatch(r"([0-9]+)([kmg]?)b?", str(size).lower())
    if not match or int(match[1]) == 0:
        raise ValueError("Compose shm_size needs a positive number of bytes or k, m, g units")
    powers = {"": 0, "k": 1, "m": 2, "g": 3}
    return str(int(match[1]) * 1024 ** powers[match[2]])


def _words(value: Any, key: str) -> list[str]:
    if isinstance(value, str):
        return ["CMD-SHELL", value] if key == "healthcheck.test" else shlex.split(value)
    if isinstance(value, list) and all(isinstance(arg, str) for arg in value):
        return value
    raise ValueError(f"Compose {key} must be a string or list of strings")


def _merge(service: dict, changes: dict) -> None:
    for key, value in changes.items():
        if key == "environment":
            service.setdefault(key, {}).update(_environment(value))
        elif key == "depends_on":
            service.setdefault(key, {}).update(_dependencies(value))
        elif key == "healthcheck":
            check = _mapping(value, "healthcheck", _CHECK_KEYS).copy()
            if "test" in check:
                check["test"] = _words(check["test"], "healthcheck.test")
            service.setdefault(key, {}).update(check)
        elif key == "shm_size":
            service[key] = _shm_bytes(value)
        elif key in ("command", "entrypoint"):
            service[key] = _words(value, key)
        elif key == "expose" and isinstance(value, list):
            service.setdefault(key, []).extend(str(port) for port in value)
        elif key == "user" and type(value) is int:
            service[key] = str(value)
        elif isinstance(value, str) and key != "expose":
            service[key] = value
        else:
            raise ValueError(f"invalid Compose {key}")


def _literal(text: str) -> str:
    if re.search(r"\$(?:[A-Za-z_]|\{)", text.replace("$$", "")):
        raise ValueError("Compose variable interpolation is unsupported. Use $$ for a literal dollar.")
    return text.replace("$$", "$")


def _read_services(path: Path) -> dict[str, dict]:
    if path.is_symlink() or not path.is_file():
        raise ValueError("expected a regular Compose file")
    try:
        document = yaml.load(path.read_text(encoding="utf-8"), Loader=_ProjectLoader)
    except yaml.YAMLError as exc:
        raise ValueError(f"invalid Compose YAML in {path.name}") from exc
    project = _mapping(document, "project", {"services"})
    entries = _mapping(project.get("services"), "services")
    if not entries:
        raise ValueError("Compose needs at least one service")
    unsupported = []
    for name, spec in entries.items():
        fields = _mapping(spec, f"service {name!r}")
        unsupported.extend(f"{name}.{key}" for key in fields.keys() - _SERVICE_KEYS)
    if unsupported:
        raise ValueError(f"{path.name} uses unsupported Compose fields {', '.join(sorted(unsupported))}")
    return entries


def load_project(files: list[Path], image: str, environment: dict[str, str]) -> dict:
    services: dict[str, dict] = {"main": {"image": image, "command": ["sh", "-c", "sleep infinity"]}}
    for path in files:
        for name, fields in _read_services(path).items():
            _merge(services.setdefault(name, {}), fields)
    for name, service in services.items():
        if not service.get("image"):
            raise ValueError(f"Compose service {name!r} needs a prebuilt image")
        for key in ("image", "working_dir", "hostname", "network_mode", "user"):
            if key in service:
                service[key] = _literal(service[key])
        for key in ("entrypoint", "command", "expose"):
            if key in service:
                service[key] = [_literal(item) for item in service[key]]
        if "environment" in service:
            service["environment"] = {k: _literal(v) for k, v in service["environment"].items()}
        check = service.get("healthcheck", {})
        if "test" in check:
            check["test"] = [_literal(item) for item in check["test"]]
    services["main"].setdefault("environment", {}).update(environment)
    return {"main": "main", "services": services}
