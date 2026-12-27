"""Check the fast runner's test selection and exit status without rebuilding Rust."""

import json
import runpy
import subprocess
import sys
from pathlib import Path
from unittest.mock import patch


script = Path(__file__).resolve().parents[2] / "scripts/test-fast.py"
with patch("os.cpu_count", return_value=2):
    runner = runpy.run_path(str(script))

commands = runner["test_commands"]
with patch("subprocess.check_output", return_value="ui_a: test\nui_b: test\nui_c: test\n") as listing:
    groups = commands("kopipe_ui-test", "ui_")
    assert listing.call_args.args[0] == ["kopipe_ui-test", "ui_", "--list", "--format", "terse"]
    assert len(groups) == 2
    assert sorted(name for group in groups for name in group[3:]) == ["ui_a", "ui_b", "ui_c"]
    assert all(group[:3] == ["kopipe_ui-test", "--exact", "--test-threads=1"] for group in groups)
    assert commands("kopipe_ui-test", "--list") == [["kopipe_ui-test", "--list"]]

artifacts = [
    {"reason": "build-finished", "success": True},
    {"executable": "program", "profile": {"test": False}},
    {"executable": "suite", "manifest_path": "crate/Cargo.toml", "profile": {"test": True}},
]
jobs = []


def run(command, *, cwd, **kwargs):
    if "--no-run" in command:
        output = "\n".join(map(json.dumps, artifacts)).encode()
        return subprocess.CompletedProcess(command, 0, stdout=output)
    jobs.append((command, cwd))
    return subprocess.CompletedProcess(command, 7 if command == ["suite"] else 0, stdout=b"")


with patch.object(sys, "argv", [str(script)]), patch("subprocess.run", run):
    assert runner["main"]() == 7
assert len(jobs) == 2
assert (["suite"], Path("crate")) in jobs
assert any("--doc" in command and "--workspace" in command for command, _ in jobs)
