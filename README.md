# kopipe

**A Human-first, Agentic Clipboard Manager for Linux (Wayland / Hyprland / Omarchy), macOS, & Windows.**

> **Why "kopipe"?** *kopipe* is the Romaji spelling of Japanese **コピペ** (*kopipe*), the everyday Japanese shorthand for **copy & paste**.

Built in **Rust + GPUI**, `kopipe` combines a fast, keyboard-first clipboard overlay with an Agent-First CLI (`--json` + `SKILL.md`), a native **Model Context Protocol (MCP)** server, and an isolated **Secret Vault** with Just-in-Time approval for AI coding agents.

---

## Why kopipe?

- **Agentic by Design (CLI + Skill & MCP)**:
  - **CLI + Agent Skill (Recommended for coding agents)**: Zero token overhead via `--json` output across all commands, full CLI parity (`get`, `write`, `pin`, `shell-history`, `snippet`, `secret`), and official `SKILL.md` (`npx skills add Kairi/kopipe`).
  - **Built-in MCP Server (`kopipe mcp`)**: For Claude Desktop, native base64 image inspection, or sandboxed shells — with one-command setup (`kopipe mcp install`).
- **Isolated Secret Vault & Zero-Knowledge Execution**: Automatically detects and quarantines API keys, tokens, JWTs, and PEM private keys away from normal history. Agents see only masked metadata (`kopipe secret list --json` / `secret_list`) and must request explicit user approval (**Allow Once / Allow Session / Deny**). With `kopipe secret exec --env KEY=<id> -- <cmd>`, secrets are injected straight into the child process without ever entering the LLM context.
- **Unified Configuration (UI + `config.toml` + CLI)**: Toggle and reorder tabs, enable/disable features, and tune privacy/MCP policies from the built-in GPUI Settings View (`Ctrl+,`), `~/.config/kopipe/config.toml`, or `kopipe config` — hot-reloaded live.
- **Fast & Native**:
  - **Linux (Hyprland / Omarchy first-class)**: Native Wayland `ext-data-control-v1` / `zwlr-data-control-v1` watcher, non-intrusive LayerShell overlay, smart auto-paste (`Ctrl+Shift+V` for terminals, `Ctrl+V` for GUI apps), Omarchy live theme sync & bar widget.
  - **macOS**: Native `pbcopy`/`pbpaste` watcher, floating GPUI overlay, `Cmd+V` auto-paste, color picker, and LaunchAgent auto-start.
  - **Windows**: Native Win32 clipboard watcher (text, PNG/DIB images, `CF_HDROP` files, and Windows password-manager privacy flags), floating GPUI overlay anchored near caret/cursor, `SendInput` auto-paste (`Ctrl+Shift+V` for Windows Terminal / `Ctrl+V` for GUI apps), PowerShell PSReadLine history tab, Windows Dark/Light theme sync, and Registry login auto-start.
- **CJK Romanized Search & Power Features**: Type Latin letters with IME off to search **Japanese** (`kensaku` → `検索`), **Chinese Pinyin** (`zhongwen` / `zw` → `中文`), and **Korean Romaja** (`hangugeo` / `keullipbodeu` → `한국어` / `클립보드`). Plus Snippets with custom/choice variables (`{{env|dev|stg|prod}}`), Shell History tab (`bash`/`zsh`/`fish`), Recent Files tab, inline Text & Image Editor (Crop / Highlight / Mosaic / Resize), and Color Picker (HEX / RGB / HSL / OKLCH).

---

## Quick Installation

### 1. One-liner (Linux & macOS)

```bash
curl -fsSL https://raw.githubusercontent.com/Kairi/kopipe/main/install.sh | bash
```

### 1b. One-liner (Windows PowerShell)

```powershell
irm https://raw.githubusercontent.com/Kairi/kopipe/main/install.ps1 | iex
```

This downloads the pre-built release binary for your platform, installs it to `~/.local/bin/kopipe` (or `%LOCALAPPDATA%\kopipe\bin\kopipe.exe` on Windows), and runs `kopipe setup` (config, shell completions, systemd/LaunchAgent/Windows startup service, and Hyprland bindings).

To connect your AI coding agents, pick either (or both):

```bash
# Option A (Recommended for coding agents — zero token overhead): install the Agent Skill
npx skills add Kairi/kopipe

# Option B (For Claude Desktop, image blocks, or sandboxed shells): register MCP
kopipe mcp install --target all

kopipe doctor
```

### 2. Omarchy Plugin (One Command)

```bash
omarchy plugin add https://github.com/Kairi/kopipe.git --enable
```

If `kopipe` is not installed yet, clicking the bar widget automatically bootstraps it.

### 3. Build from Source

```bash
git clone https://github.com/Kairi/kopipe.git
cd kopipe
./install.sh
```

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Enter` | Paste selected item / expand snippet |
| `Shift+Enter` | Copy only (or copy file path in `Files` tab) |
| `Alt+1` .. `Alt+9` | Quick paste item 1–9 |
| `Ctrl+N` / `Ctrl+P` or `↓` / `↑` | Move selection |
| `Shift+↓` / `Shift+↑` | Multi-select items for batch paste (`Enter` joins with newline) |
| `Tab` / `Shift+Tab` | Switch category tab (order & visibility customizable) |
| `Ctrl+1` .. `Ctrl+9`, `0`, `-`, `=` | Jump directly to tab 1–12 |
| `Ctrl+F` | Cycle Atuin-style scope (`Global` → `App` → `Host`) |
| `Ctrl+S` | Pin/unpin item or secret (or Save & Paste in edit mode) |
| `Ctrl+E` | Inline edit (text editor or image editor with Crop/Arrow/Highlight/Mosaic/JPEG/WebP) |
| `Ctrl+O` | Open selected URL in browser |
| `Ctrl+/` | Toggle Compact 1-pane mode |
| `Ctrl+L` | Toggle Expanded Preview mode |
| `Ctrl+A` | Create new snippet |
| `Ctrl+K` | Pick screen color |
| `Ctrl+,` | Open built-in Settings View |
| `Ctrl+D` | Delete selected item / snippet / secret |
| `Esc` | Close settings / cancel edit → clear search → close overlay |

---

## CLI Reference

```bash
# Core (all query/mutation commands support `--json`)
kopipe daemon                               # Start background clipboard watcher & IPC server
kopipe toggle                               # Toggle GPUI overlay (bind to Super+Ctrl+V)
kopipe ui [--tab all|snippets|prompts|shell|secrets|colors|files|trash]
kopipe status [--json]                      # Show daemon status & counts
kopipe pause | resume                       # Toggle incognito mode
kopipe search <query> [--json]              # Search history (Japanese Romaji, Chinese Pinyin, Korean Romaja)
kopipe get [id] [--json]                    # Read latest or specific clipboard item
kopipe export [id] [output] [--json]        # Export text or image item directly to a file
kopipe write <text> [--no-record] [--json]  # Write text to clipboard
kopipe pin <id> [--json]                    # Toggle pin state
kopipe shell-history [query] [--json]       # Search bash / zsh / fish command history
kopipe stats [--json]                       # Atuin-style history statistics

# Unified Configuration
kopipe config show | path | edit | reset | reload [--json]
kopipe config get <key> [--json]            # e.g. kopipe config get ui.tabs
kopipe config set <key> <value>             # e.g. kopipe config set features.auto_paste false

# Secrets, Hooks & Agentic MCP
kopipe secret list | add | delete | get | audit [--json]
kopipe secret exec --env KEY=<id> -- <cmd>  # Zero-knowledge secret env injection
kopipe hook install [--target all|claude|antigravity]
kopipe hook prompt | response [--agent claude|agy]
kopipe mcp [--read-only]                    # Run stdio MCP server
kopipe mcp install [--target all|claude|antigravity|cursor|codex]
kopipe mcp print-config [--read-only]

# Snippets & Utilities
kopipe snippet list | add | delete | import
kopipe pick-color --format oklch
kopipe ocr [--file image.png] [--json]      # Screen region / image OCR to clipboard
kopipe setup [--mcp] [--no-service] [--no-bindings]
kopipe doctor
kopipe completion bash | zsh | fish
```

---

## Documentation

- [Configuration Guide](docs/configuration.md) — `config.toml` reference, CLI config commands, and GPUI Settings View
- [Agentic MCP & Secret Vault Guide](docs/mcp.md) — MCP tools, agent registration, permission model, and audit logs
- [Changelog](CHANGELOG.md)

## License

[MIT](LICENSE)
