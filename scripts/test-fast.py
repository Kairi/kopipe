#!/usr/bin/env python3
"""Run the workspace tests with the fast Cargo profile and isolated UI test groups."""

import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


def run_tests(binary, *args):
    if args or not Path(binary).name.startswith("kopipe_ui-"):
        return subprocess.call([binary, *args])

    listing = subprocess.check_output([binary, "--list", "--format", "terse"], text=True)
    lines = listing.splitlines()
    names = [line.removesuffix(": test") for line in lines if line.endswith(": test")]
    workers = min(8, os.cpu_count() or 1, len(names))
    if workers < 2 or len(set(names)) != len(lines):
        return subprocess.call([binary])

    def run_group(group):
        return subprocess.run(
            [binary, "--exact", "--test-threads=1", *group],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )

    groups = [names[i::workers] for i in range(workers)]
    print(f"Running {len(names)} UI tests in {workers} processes", flush=True)
    status = 0
    with ThreadPoolExecutor(max_workers=workers) as pool:
        for result in pool.map(run_group, groups):
            sys.stdout.buffer.write(result.stdout)
            status = status or result.returncode
    return status


def main():
    if sys.argv[1:2] == ["--runner"]:
        return run_tests(*sys.argv[2:])

    script = Path(__file__).resolve()
    root = script.parent.parent
    cargo = ["cargo", "test", "--workspace", "--locked", "--profile", "fast"]
    if sys.argv[1:]:
        return subprocess.call([*cargo, *sys.argv[1:]], cwd=root)

    runner = json.dumps([sys.executable, str(script), "--runner"], ensure_ascii=False)
    status = subprocess.call(
        [*cargo, "--tests", "--config", f"target.'cfg(all())'.runner={runner}"],
        cwd=root,
    )
    return status or subprocess.call([*cargo, "--doc"], cwd=root)


if __name__ == "__main__":
    sys.exit(main())
