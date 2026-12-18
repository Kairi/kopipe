# kopipe (v0 — Experimental)

> **Status: v0.1.0 (Pre-release / WIP)** — Core Wayland clipboard manager, GPUI overlay, Romaji search, snippets, color tools, image editor, and Omarchy bar widget are working locally. MCP server (`kopipe mcp`) and cross-machine sync are next on the v0 → v1 roadmap.

A fast, keyboard-first clipboard manager for **Linux (Wayland / Hyprland / Omarchy)** built with **Rust + GPUI** (`gpui-kit`), inspired by **Paco** (`paco.tools`) and **Atuin** (`atuin.sh`).

## Features

- **Non-intrusive Wayland LayerShell Overlay**: Opens centered above tiled/fullscreen windows (`zwlr_layer_shell_v1`) without disturbing your tiling layout.
- **Native Wayland Clipboard Watcher**: Uses `ext-data-control-v1` / `zwlr-data-control-v1` directly (text, URLs, colors, images, file URIs).
- **Romaji → Japanese/Kanji Search**: Type `kensaku` or `kennsaku` with IME off to match `検索`, `nihongo` / `nihonngo` / `nihonn` for `日本語`, powered by `ib-matcher` + embedded JMdict.
- **Smart Auto-Paste**: Inspects the previously focused Hyprland window (`Ctrl+Shift+V` for terminals, `Ctrl+V` for GUI apps), plus `Shift+Enter` for copy-only.
- **Privacy First**: Skips `x-kde-passwordManagerHint` offers *before* reading clipboard bytes, excludes password manager apps (`1password`, `bitwarden`, `keepassxc`, etc.), stores DB/blobs/socket with `0600` permissions, and supports Incognito/Pause mode.
- **Snippets & Custom Variables**: Organize reusable templates in folders with built-ins (`{{date}}`, `{{time}}`, `{{clipboard}}`, `{{hostname}}`) and interactive variables (`{{name:default}}`, `{{env|dev|stg|prod}}`), plus JSON & Clipy XML import.
- **Atuin-Inspired History & Sync-Ready Store**: Tracks source app, host, frequency, and records every mutation into an append-only `sync_records` log (`ULID` + `host_id` + tombstones) ready for future E2E encrypted cross-machine sync.
- **Inline Text & Image Editing**: Press `Ctrl+E` to edit text inline or launch the full-width image editor (**Crop**, **Highlight**, **Mosaic** redaction, **75% / 50% Resize**, **Undo / Reset**).
- **Recent Files & Color Tools**: Browse recent files from `~/Downloads`, `~/Desktop`, `~/Pictures` with image previews, and sample screen colors via `hyprpicker` with one-click **HEX / RGB / HSL / OKLCH** conversion.
- **Omarchy Integration**: Live-reads `~/.config/omarchy/current/theme/colors.toml` and ships a validated Omarchy QML bar plugin (`omarchy/plugin/`).

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Enter` | Paste selected item / expand snippet |
| `Shift+Enter` | Copy only (or copy file path in `Files` tab) |
| `Alt+1` .. `Alt+9` | Quick paste item 1–9 |
| `Ctrl+N` / `Ctrl+P` or `↓` / `↑` | Move selection |
| `Tab` / `Shift+Tab` | Switch category (`All`, `Pinned`, `Snippets`, `Text`, `Images`, `Links`, `Files`, `Colors`) |
| `Ctrl+F` | Cycle Atuin-style scope (`Global` → `App` → `Host`) |
| `Ctrl+S` | Pin/unpin item (or Save & Paste in edit mode) |
| `Ctrl+E` | Inline edit (text editor or full-width image editor) |
| `Ctrl+Enter` | Paste edited text/image |
| `Ctrl+A` | Create new snippet |
| `Ctrl+K` | Launch `hyprpicker` color picker |
| `Ctrl+D` | Delete selected item / snippet |
| `Esc` | Cancel edit → clear search → close overlay |

## CLI Commands

```bash
kopipe daemon                               # Start background Wayland watcher & IPC server
kopipe ui [--tab colors|files|snippets|all] # Open GPUI overlay
kopipe toggle                               # Toggle GPUI overlay (bind to a Hyprland shortcut)
kopipe status                               # Show daemon status & counts
kopipe pause | resume                       # Toggle incognito/pause mode
kopipe search <query>                       # Search history (supports Romaji -> Kanji)
kopipe stats                                # Atuin-style history statistics
kopipe pick-color --format oklch            # Sample screen color via hyprpicker
kopipe snippet list | add | delete | import # Manage or import (JSON / Clipy XML) snippets
kopipe mcp [--read-only]                    # Run stdio MCP server for AI coding agents
kopipe mcp print-config [--read-only]       # Print MCP JSON config snippet
```

## AI / MCP Integration (`kopipe mcp`)

Inspired by [Atuin MCP](https://docs.atuin.sh/latest/ai/mcp/), `kopipe` ships a built-in stdio Model Context Protocol server so AI coding agents (Antigravity, Claude Code, Codex, Cursor, etc.) can read, search (including Romaji → Kanji), and write your clipboard history & snippets:

```bash
kopipe mcp print-config
```

Available MCP tools:
- `clipboard_search`: Search clipboard history (supports Romaji → Kanji, `kind`, `pinned_only`, `source_app`)
- `clipboard_get`: Read full text or base64 PNG image content block for a specific item or the latest copy
- `clipboard_write`: Write text to the live Wayland clipboard (disabled with `--read-only`)
- `snippet_list` / `snippet_save`: Search or create reusable snippet templates
- `clipboard_stats`: Atuin-style clipboard usage statistics

## Omarchy Installation

```bash
chmod +x omarchy/install-local.sh
./omarchy/install-local.sh
omarchy plugin enable kairi.kopipe --section right
```

`install-local.sh` also registers Hyprland keybindings automatically (in `~/.config/hypr/bindings.lua` on Omarchy Lua configs, or `~/.config/hypr/bindings.conf` otherwise) and reloads Hyprland:
- **`Super+Ctrl+V`**: Toggle centered `kopipe` overlay (replaces Omarchy's default clipboard manager binding)
- **`Super+Alt+C`**: Pick screen color and open `Colors` tab

Bar widget mouse controls:
- **Left-click**: Toggle `kopipe` overlay
- **Right-click**: Pause / resume clipboard recording (incognito mode)
- **Middle-click**: Pick screen color and open `Colors` tab
