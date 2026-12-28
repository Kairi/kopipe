#!/usr/bin/env python3
"""Run workspace tests concurrently with the fast Cargo profile."""

import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


WORKERS = min(12, os.cpu_count() or 1)


def test_commands(binary, *args):
    # Leave libtest options such as --list, --ignored and --nocapture intact.
    if not Path(binary).name.startswith("kopipe_ui-") or any(arg.startswith("-") for arg in args):
        return [[binary, *args]]

    listing = subprocess.check_output([binary, *args, "--list", "--format", "terse"], text=True)
    lines = listing.splitlines()
    names = [line.removesuffix(": test") for line in lines if line.endswith(": test")]
    workers = min(WORKERS, len(names))
    if workers < 2 or len(set(names)) != len(lines):
        return [[binary, *args]]

    print(f"Running {len(names)} UI tests in {workers} processes", flush=True)
    return [
        [binary, "--exact", "--test-threads=1", *names[i::workers]]
        for i in range(workers)
    ]


def run_tests(jobs):
    if len(jobs) == 1:
        cwd, command = jobs[0]
        return subprocess.call(command, cwd=cwd)

    def run(job):
        cwd, command = job
        return subprocess.run(command, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)

    status = 0
    with ThreadPoolExecutor(max_workers=WORKERS) as pool:
        for result in pool.map(run, jobs):
            print(f"Running {Path(result.args[0]).name}", flush=True)
            sys.stdout.buffer.write(result.stdout)
            status = status or result.returncode
    return status


def main():
    args = sys.argv[1:]
    if args[:1] == ["--runner"]:
        return run_tests([(None, cmd) for cmd in test_commands(*args[1:])])

    script = Path(__file__).resolve()
    root = script.parent.parent
    cargo = ["cargo", "test", "--locked", "--profile", "fast"]
    if args and args != ["--workspace"]:
        runner = json.dumps([sys.executable, str(script), "--runner"], ensure_ascii=False)
        config = f"target.'cfg(all())'.runner={runner}"
        return subprocess.call([*cargo, "--config", config, *args], cwd=root)

    cargo.append("--workspace")
    build = subprocess.run(
        [*cargo, "--no-run", "--message-format=json-render-diagnostics"],
        cwd=root, stdout=subprocess.PIPE,
    )
    if build.returncode:
        return build.returncode

    # --no-run emits test executables but leaves doctests to rustdoc.
    # Start longer non-UI suites (e.g. E2E CLI/HTTP tests) alongside UI shards to cut tail latency.
    suite_jobs = []
    ui_jobs = []
    for line in build.stdout.splitlines():
        artifact = json.loads(line)
        if artifact.get("executable") and artifact["profile"]["test"]:
            cwd = Path(artifact["manifest_path"]).parent
            exe = artifact["executable"]
            target_list = ui_jobs if Path(exe).name.startswith("kopipe_ui-") else suite_jobs
            target_list.extend((cwd, cmd) for cmd in test_commands(exe))
    jobs = [*suite_jobs, *ui_jobs, (root, [*cargo, "--doc"])]
    if len(jobs) == 1:
        return subprocess.call(cargo, cwd=root)
    return run_tests(jobs)


if __name__ == "__main__":
    sys.exit(main())
