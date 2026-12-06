"""The examples the docs site shows (examples/): each compiles and imports
only what dvm exports; the one that needs no platform runs, and the rest
run against a platform with a real dvm."""

import ast
import os
import runpy
import subprocess
import sys
from pathlib import Path

import pytest

import dvm

EXAMPLES = sorted((Path(__file__).parent.parent / "examples").glob("*.py"))
OFFLINE = {"output_frame.py"}


@pytest.mark.parametrize("path", EXAMPLES, ids=lambda path: path.name)
def test_an_example_compiles_and_imports_what_dvm_exports(path):
    tree = ast.parse(path.read_text(), filename=str(path))
    compile(tree, str(path), "exec")
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom) and node.module == "dvm":
            for alias in node.names:
                assert alias.name in dvm.__all__, f"{path.name} imports {alias.name}"


def test_the_output_frame_example_reads_its_frame():
    runpy.run_path(str(EXAMPLES[0].parent / "output_frame.py"), run_name="__main__")


@pytest.mark.platform
@pytest.mark.skipif(os.environ.get("DVM_TEST_IN_DVM") != "1",
                    reason="reads its recording back, which only a real dvm keeps")
@pytest.mark.parametrize(
    "path", [path for path in EXAMPLES if path.name not in OFFLINE], ids=lambda path: path.name
)
def test_an_example_runs_on_the_platform(path):
    source = str(Path(dvm.__file__).parent.parent)
    environment = {**os.environ, "PYTHONPATH": source}
    finished = subprocess.run(
        [sys.executable, str(path)], env=environment, capture_output=True, timeout=30,
    )
    assert finished.returncode == 0, finished.stderr.decode(errors="replace")
