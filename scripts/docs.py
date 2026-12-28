"""Refresh documented keys from Rust and check local links without compiling GPUI."""

import argparse
import html
import re
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
TABLES = {"README.md", "docs/configuration.md", "site/manual.html", "site/guide-ja.html"}


def key_label(chord):
    names = {"up": "↑", "down": "↓", "left": "←", "right": "→",
             "pageup": "PageUp", "pagedown": "PageDown", "escape": "Esc"}
    return "+".join(names.get(part, part.capitalize()) for part in chord.split("-"))


def read_module_sources(crate_rel):
    """Read a Rust module file plus any sibling submodule files (`foo.rs` + `foo/*.rs` or `foo/mod.rs`)."""
    base = ROOT / "crates" / crate_rel
    sources = []
    if base.is_file():
        sources.append(base)
        sibling_dir = base.with_suffix("")
        if sibling_dir.is_dir():
            sources.extend(sorted(p for p in sibling_dir.rglob("*.rs") if p.name != "tests.rs"))
    else:
        mod_file = base.with_suffix("") / "mod.rs"
        if mod_file.is_file():
            sources.append(mod_file)
            sources.extend(sorted(p for p in mod_file.parent.rglob("*.rs") if p != mod_file and p.name != "tests.rs"))
    if not sources:
        raise ValueError(f"Expected Rust source module at crates/{crate_rel}")
    return "\n".join(p.read_text(encoding="utf-8") for p in sources)


def extract_section(text, start_marker, end_marker, label):
    if start_marker not in text:
        raise ValueError(f"Could not find {start_marker!r} while reading {label}")
    rest = text.split(start_marker, 1)[1]
    if end_marker not in rest:
        raise ValueError(f"Could not find closing {end_marker!r} after {start_marker!r} in {label}")
    return rest.split(end_marker, 1)[0]


def bindings():
    # shortcut: read literal bindings for docs-only CI. Export from Rust if they're computed at runtime.
    app = read_module_sources("kopipe-app/src/tabs.rs")
    ids = dict(re.findall(r'Self::(\w+)\s*=>\s*"(\w+)"', app))
    if not ids:
        raise ValueError("Could not parse CategoryTab IDs from kopipe-app/src/tabs.rs")
    labels = extract_section(
        read_module_sources("kopipe-app/src/i18n.rs"),
        "pub fn tab_label(",
        "\n    }",
        "kopipe-app/src/i18n.rs",
    )
    titles = {key: (en or shared, ja or shared) for key, en, ja, shared in re.findall(
        r'"(\w+)"\s*=>\s*(?:self\.pick\(\s*"([^"]+)",\s*"([^"]+)"|"([^"]+)")', labels)}
    keys = {}
    for tab, chord, display in re.findall(r'Self::(\w+)\s*=>\s*\("([^"]+)",\s*"([^"]+)"\)', app):
        if key_label(chord) != display:
            raise ValueError(f"Check {tab} in CategoryTab::mnemonic")
        keys["tab." + ids[tab]] = display

    order = extract_section(
        read_module_sources("kopipe-core/src/config.rs"),
        "pub const ALL_TAB_IDS:",
        "];",
        "kopipe-core/src/config.rs",
    )
    tabs = [(key, *titles[key], keys["tab." + key]) for key in re.findall(r'"(\w+)"', order)]
    ui_tabs = read_module_sources("kopipe-ui/src/tabs.rs")
    positions = extract_section(ui_tabs, "const POSITIONS:", "];", "kopipe-ui/src/tabs.rs")
    chords = re.findall(r'\("([^"]+)",\s*"([^"]+)"\)', positions)
    columns = len(tabs) // 2
    expected = [f"{prefix}-{n}" for prefix in ("ctrl", "ctrl-shift") for n in range(1, columns + 1)]
    if not columns or len(chords) != len(tabs) or chords != [(c, key_label(c)) for c in expected]:
        raise ValueError("Check tab positions and the two-row shortcut table headers")

    for (name, *_), (_, label) in zip(tabs, chords):
        keys["position." + name] = label
    for chord, tab in re.findall(r'KeyBinding::new\(\s*"([^"]+)",\s*JumpTab::Named\(CategoryTab::(\w+)\)', ui_tabs):
        keys["jump." + ids[tab]] = key_label(chord)

    popup = read_module_sources("kopipe-ui/src/lib.rs") + read_module_sources("kopipe-ui/src/insert_history.rs")
    pattern = r'KeyBinding::new\(\s*"([^"]+)",\s*(\w+),\s*Some\("([^"]+)"\)'
    for chord, action, context in re.findall(pattern, popup):
        if (context == "KopipePopup" or action in {"SaveOnly", "SelectQuery", "ConfirmPurge", "InsertFromHistory"}
                or (context == "KopipeDiscard" and action == "ConfirmDiscard")):
            key = key_label(chord)
            if action in keys and keys[action] != key:
                action += ".2"
            if action in keys and keys[action] != key:
                raise ValueError(f"Check the alternate keys for {action}")
            keys[action] = key
    if not keys:
        raise ValueError("No keyboard bindings were extracted from Rust sources")
    return keys, tabs


def tab_table(path, text, tabs):
    middle = len(tabs) // 2
    rows = []
    for i, pair in enumerate(zip(tabs[:middle], tabs[middle:]), 1):
        if path == "README.md":
            cells = " | ".join(f"{en} · `{key}`" for _, en, _, key in pair)
        elif path == "docs/configuration.md":
            cells = " | ".join(f"{en} (`{key}`) | `{name}`" for name, en, _, key in pair)
        else:
            cells = "".join(f"<td>{html.escape(ja if path.endswith('guide-ja.html') else en)} "
                            f"<kbd>{key}</kbd></td>" for _, en, ja, key in pair)
            rows.append(f'              <tr><th scope="row">{i}</th>{cells}</tr>')
            continue
        rows.append(f"| {i} | {cells} |")
    pattern = (r'(^\| Column \|.*\n\| --- .*\n)(?:\| .*\n)+' if path.endswith(".md") else
               r'(<table class="tab-shortcuts".*\n.*\n\s*<tbody>\n)(?: +<tr>.*\n)+')
    result, count = re.subn(pattern, lambda m: m[1] + "\n".join(rows) + "\n", text, flags=re.M)
    if count != 1:
        raise ValueError(f"Expected one tab shortcut table in {path}")
    return result


def sync(path, text, keys, tabs):
    if path in TABLES:
        text = tab_table(path, text, tabs)
    if path.endswith(".md"):
        return re.sub(r'(?<!`)(<!--key:([\w.]+)-->`)[^`\n]+`', lambda m: m[1] + keys[m[2]] + "`", text)
    return re.sub(r'(data-key="([\w.]+)">)[^<]*', lambda m: m[1] + html.escape(keys[m[2]]), text)


class Page(HTMLParser):
    def __init__(self, text):
        super().__init__()
        self.ids, self.links = set(), []
        self.feed(text)
        self.close()

    def handle_starttag(self, tag, attrs):
        for name, value in attrs:
            if name == "id":
                self.ids.add(value)
            elif name in ("href", "src", "poster") and value:
                self.links.append((self.getpos()[0], value))


def broken_links(pages):
    for page, parsed in pages.items():
        for line, link in parsed.links:
            url = urlsplit(link)
            if url.scheme or url.netloc:
                continue
            target = (page.parent / unquote(url.path)).resolve() if url.path else page
            if target.is_dir():
                target /= "index.html"
            if not target.is_file() or (url.fragment and target in pages
                                        and unquote(url.fragment) not in pages[target].ids):
                yield f"{page.name}:{line} broken link {link}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="update the shortcut references")
    args = parser.parse_args()
    keys, tabs = bindings()
    pages, changes = {}, {}
    for path in [ROOT / "README.md", ROOT / "docs/configuration.md", *sorted((ROOT / "site").glob("*.html"))]:
        text = path.read_text(encoding="utf-8")
        try:
            updated = sync(path.relative_to(ROOT).as_posix(), text, keys, tabs)
        except KeyError as err:
            raise SystemExit(f"{path.name} references an unknown shortcut {err}") from None
        if updated != text:
            changes[path] = updated
        if path.suffix == ".html":
            pages[path] = Page(updated)
    problems = list(broken_links(pages))
    for path, updated in changes.items():
        if args.write:
            path.write_text(updated, encoding="utf-8")
            print(f"Updated {path.name}")
        else:
            problems.append(f"{path.name} has outdated shortcuts. Run 'just sync'.")
    if problems:
        raise SystemExit("\n".join(problems))
    print(f"Checked {len(tabs)} tabs, shortcut references and links on {len(pages)} pages.")


if __name__ == "__main__":
    main()
