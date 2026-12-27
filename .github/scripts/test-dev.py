"""Check the development commands and CI selection without building Rust."""

import os
import runpy
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import call, patch

root = Path(__file__).resolve().parents[2]
docs = runpy.run_path(str(root / "scripts/docs.py"))
keys, tabs = docs["bindings"]()
sync = docs["sync"]
for name, stale in [("a.html", '<kbd data-key="OpenSettings">old</kbd>'),
                    ("a.md", '<!--key:OpenSettings-->`old`')]:
    updated = sync(name, stale, keys, tabs)
    assert keys["OpenSettings"] in updated and "old" not in updated
    assert sync(name, updated, keys, tabs) == updated
example = '`<!--key:OpenSettings-->` before a `code span`'
assert sync("a.md", example, keys, tabs) == example
for path in docs["TABLES"]:
    text = (root / path).read_text(encoding="utf-8")
    reordered = sync(path, text, keys, tabs[::-1])
    assert reordered != text and sync(path, reordered, keys, tabs) == text

page = root / "site/index.html"
links = docs["Page"]('<a href="#ok" id="ok"></a><a href="#missing"></a>')
assert list(docs["broken_links"]({page: links})) == ["index.html:1 broken link #missing"]

# An edit during a failed check and the next save should trigger just one retry.
watch = runpy.run_path(str(root / "scripts/watch.py"))["watch"]
states = iter([1, 1, 2, 3, 3, 3, 3])
with patch.dict(watch.__globals__, snapshot=lambda: next(states)), patch("time.sleep"), patch("builtins.print"), \
        patch("subprocess.call", side_effect=[1, 0]) as check:
    try:
        watch()
    except StopIteration:
        pass
    assert check.call_args_list == [call(["just", "check"])] * 2

with TemporaryDirectory() as folder:
    repo = Path(folder)
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)

    def git(*args):
        return subprocess.check_output(["git", *args], cwd=repo, env=env, text=True).strip()

    def commit():
        git("add", "-A")
        git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "test")
        return git("rev-parse", "HEAD")

    def scope(base):
        return subprocess.check_output(
            ["bash", str(root / ".github/scripts/ci-scope.sh"), base],
            cwd=repo, env=env, text=True, stderr=subprocess.PIPE,
        ).strip()

    git("init", "-q")
    (repo / "main.rs").write_text("fn main() {}")
    base = commit()
    (repo / "docs").mkdir()
    (repo / "docs/guide.md").write_text("guide")
    (repo / "README.md").write_text("intro")
    docs_only = commit()
    assert scope(base) == "build=false"
    assert scope("") == scope("0" * 40) == "build=true"
    (repo / "main.rs").rename(repo / "docs/main.rs")
    commit()
    assert scope(docs_only) == scope(base) == "build=true"
