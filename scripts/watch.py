"""Recheck saved Rust files without running multiple Cargo processes at once."""

import subprocess
import time
from pathlib import Path


def snapshot():
    files = [Path("Cargo.toml"), Path("Cargo.lock"), Path(".cargo/config.toml"), Path(".cargo/config")]
    files.extend(Path("crates").rglob("*"))
    changes = {}
    for path in files:
        if "target" in path.parts:
            continue
        try:
            if path.is_file():
                stat = path.stat()
                changes[path] = (stat.st_mtime_ns, stat.st_size)
        except FileNotFoundError:
            pass  # An editor replaced a file between the two checks.
    return changes


def watch():
    previous = snapshot()
    checked = None
    while True:
        current = snapshot()
        if current == previous and current != checked:
            checked = current
            subprocess.call(["just", "check"])
            print("Watching for changes. Press Ctrl+C to stop.", flush=True)
        previous = current
        time.sleep(0.25)


if __name__ == "__main__":
    try:
        watch()
    except KeyboardInterrupt:
        pass
