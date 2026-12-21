# kopipe

[![CI (Linux · macOS · Windows)](https://github.com/Kairi/kopipe/actions/workflows/ci.yml/badge.svg)](https://github.com/Kairi/kopipe/actions/workflows/ci.yml)
![Platforms: Linux | macOS | Windows](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-blue)
![Tests: 85 across 9 crates + Headless GPUI UI](https://img.shields.io/badge/tests-85%20automated%20(incl.%20headless%20GPUI)-brightgreen)
![Languages: EN | JA | ZH | KO](https://img.shields.io/badge/UI%20languages-EN%20%7C%20JA%20%7C%20ZH%20%7C%20KO-purple)
[![License: MIT](https://img.shields.io/badge/license-MIT-informational)](LICENSE)

**A Shared Working Memory (Shared Context Bus) & Agentic Clipboard Manager for Humans and AI Coding Agents — built in Rust + GPUI for Linux (Wayland / Hyprland / Omarchy), macOS, & Windows.**

> **Why "kopipe"?** *kopipe* is the Romaji spelling of Japanese **コピペ** (*kopipe*), the everyday Japanese shorthand for **copy & paste**.

`kopipe` turns your clipboard, terminal history, snippets, OCR captures, and AI prompts into a fast, keyboard-first working memory shared cleanly between **you** and **your coding agents** — via an Agent-First CLI (`--json` + `SKILL.md`), a built-in **Model Context Protocol (MCP)** server, and an isolated **Secret Vault** with Just-in-Time approval.

<p align="center">
  <img src="site/assets/kopipe-preview.gif" alt="kopipe GPUI desktop UI live demo — bidirectional CJK ↔ English search" width="880" />
</p>

---

## Native Desktop UI (Rust + GPUI)

`kopipe` ships with a fast, frosted-glass native desktop overlay built with **Rust + GPUI** — not just a CLI tool.

| Main Overlay & Multilingual History | Inline Image Editor (`Ctrl+E`) & Auto-OCR |
| :---: | :---: |
| <img src="site/assets/kopipe-main.png" alt="kopipe Main Overlay" width="430" /> | <img src="site/assets/kopipe-image-editor.png" alt="kopipe Inline Image Editor" width="430" /> |
| **Isolated Secret Vault & JIT Approval** | **Colors & Interactive HSL / OKLCH Adjuster** |
| <img src="site/assets/kopipe-secrets.png" alt="kopipe Secret Vault" width="430" /> | <img src="site/assets/kopipe-colors.png" alt="kopipe Colors and OKLCH" width="430" /> |

<details>
<summary><strong>More UI Screenshots &amp; Workflow Demo Videos (Snippets, Shell, Settings, Agent Flows)</strong></summary>

| Snippets & Variables | Shell History (`bash`/`zsh`/`fish`/`PS`) |
| :---: | :---: |
| <img src="site/assets/kopipe-snippets.png" alt="kopipe Snippets Tab" width="430" /> | <img src="site/assets/kopipe-shell.png" alt="kopipe Shell History Tab" width="430" /> |
| **Images &amp; One-Click OCR** | **Built-in Settings &amp; 4-Language UI (`Ctrl+,`)** |
| <img src="site/assets/kopipe-images.png" alt="kopipe Images and OCR" width="430" /> | <img src="site/assets/kopipe-settings.png" alt="kopipe Settings View" width="430" /> |

#### Full Workflow Videos (MP4)
- [Full UI Showcase (`kopipe-showcase.mp4`)](site/assets/kopipe-showcase.mp4)
- [Bidirectional CJK ↔ English Search (`kopipe-cjk-search.mp4`)](site/assets/kopipe-cjk-search.mp4)
- [Agent Context Bundles &amp; Prompt Templates (`fn-context-bundles.mp4`)](site/assets/fn-context-bundles.mp4)
- [JIT Zero-Knowledge Secret Vault (`fn-jit-vault.mp4`)](site/assets/fn-jit-vault.mp4)
- [Auto-OCR &amp; Sensitive Blur Guard (`fn-ocr-blur-guard.mp4`)](site/assets/fn-ocr-blur-guard.mp4)
- [Unified Timeline &amp; Self-Explanatory Guide (`fn-timeline-guide.mp4`)](site/assets/fn-timeline-guide.mp4)

</details>

---

## Testing & Quality Assurance

`kopipe` is continuously verified on **all three desktop operating systems** (Linux, macOS, and Windows) on every push and pull request via [`.github/workflows/ci.yml`](.github/workflows/ci.yml):

| Verification Layer | Linux (`ubuntu-latest`) | macOS (`macos-latest`) | Windows (`windows-latest`) |
| --- | :---: | :---: | :---: |
| **Workspace Unit & Integration Tests** | ✅ | ✅ | ✅ |
| **Headless GPUI UI Interaction Tests** (`kopipe-ui`) | ✅ | ✅ | ✅ |
| **Release Binary Build** (`cargo build --release`) | ✅ | ✅ | ✅ |
| **Live UI Smoke Test & Screenshot Capture** | ✅ (`xvfb` + software Vulkan) | ✅ (`screencapture`) | ✅ (Win32 screen capture) |

### Automated Test Suite (85 Tests across 9 Crates)

| Crate | Tests | What Is Tested |
| --- | :---: | --- |
| `kopipe-core` | **32** | Bidirectional CJK ↔ EN search (Romaji, Pinyin, Korean Romaja, reverse IME-on Kana / 2-Beolsik / Zhuyin), color parsing & HSL adjustment, image crop/highlight/mosaic/arrow/resize/export, secret detection & masking, snippet placeholders & Clipy import, config roundtrip & legacy tab migration, 4-language locale resolution, non-overlapping corner anchoring & adaptive height placement |
| `kopipe-ui` | **12** | **Headless GPUI UI tests**: main window rendering & all-tab cycling, Romaji search & navigation, bottom-to-top reversed layout & vertical navigation, Settings view across all sections, 4-language UI rendering (`en`/`ja`/`zh`/`ko`), keyboard-only Reader View (`Ctrl+R`) & Command Palette (`Ctrl+Shift+P`), inline editors & multi-line add forms (`Ctrl+A`/`Ctrl+E`), Trash move (`Ctrl+D`), one-hand paste (`Alt+V`), Agent Context Bundle (`Ctrl+B`), Prompt promotion (`Ctrl+T`), JIT Secret Approval modal, Ctrl-hold Keyboard Guide, narrow-display popup clamping |
| `kopipe-cli` | **11** | Daemon secret quarantine & password-manager MIME policies, Claude Code & Antigravity hook extraction, MCP JSON-RPC (`initialize` / `search` / `write` / image base64 / `--read-only` guard), idempotent config setup & rollback, shell completion generation |
| `kopipe-platform-linux` | **10** | Hyprland `activewindow` parsing, Wayland MIME priority & text classification, caret & Rex terminal cursor placement, HiDPI/fractional-scale normalization & Hyprland reserved bar work-area clamping, Omarchy `colors.toml` theme sync |
| `kopipe-platform` | **6** | Shell history parsers (`bash`, `zsh` extended/metafied UTF-8, `fish`, PowerShell backtick continuations), recent file scanning & Japanese URI encoding |
| `kopipe-platform-windows` | **5** | Win32 PNG ↔ `CF_DIB` roundtrip, `CF_HDROP` file URIs, work-area corner anchoring, `COLORREF` conversion, HWND & exe extraction |
| `kopipe-store` | **5** | SQLite persistence, deduplication, concurrent connection safety, Romaji search, separate Secret Vault + audit logs, `0600` blob permissions & orphan GC |
| `kopipe-ipc` | **2** | Unix socket IPC roundtrip with `0600` permissions, UI toggle/open control socket |
| `kopipe-platform-macos` | **2** | macOS active window parsing & 16-bit color picker parsing |

### Run Tests Locally

```bash
# Run the full test suite (core, store, IPC, platform adapters, CLI, and headless GPUI UI tests)
cargo test --workspace

# Run only headless GPUI UI tests
cargo test -p kopipe-ui
```

---

## Why kopipe?

- **Shared Context Bus for Humans & Coding Agents (CLI + Skill & MCP)**:
  - **CLI + Agent Skill (Recommended for coding agents)**: Zero token overhead via `--json` output across all commands, full CLI parity (`get`, `write`, `pin`, `shell-history`, `snippet`, `secret`), and official `SKILL.md` (`npx skills add Kairi/kopipe`).
  - **Built-in MCP Server (`kopipe mcp`)**: Native base64 image inspection, Agent Context Bundles (`Ctrl+B` → `clipboard_get_bundle` / `clipboard_create_bundle`), and one-command registration (`kopipe mcp install`).
  - **Unified Timeline (`Ctrl+5`) & Prompt → Template (`Ctrl+T`)**: Browse clipboard items, AI prompts, and shell commands on one chronological timeline, and promote reusable AI prompts into parameterized snippets.
- **Isolated Secret Vault & Zero-Knowledge Execution**: Automatically detects and quarantines API keys, tokens, JWTs, and PEM private keys away from normal history. Agents see only masked metadata (`kopipe secret list --json` / `secret_list`) and must request explicit Just-in-Time user approval (**Allow Once / Allow 15m / Allow Command / Allow Session / Deny**). With `kopipe secret exec --env KEY=<id> -- <cmd>`, secrets are injected straight into the child process without ever entering the LLM context.
- **Keyboard-First Power UX**:
  - **Reader View (`Ctrl+R`)**: Full-window, keyboard-only reading mode for long text, logs, code, and prompts (`j`/`k`, `Space`/`b`, `g`/`G`, `/` in-text search + `n`/`N`, `w` wrap, `l` line numbers, `+`/`-` font size, `y` copy, `Enter` paste, `e` edit, `q`/`Esc` close).
  - **Command Palette (`Ctrl+Shift+P` / `Ctrl+Space`)**: Search and trigger any action, tab switch, or UI language change with Romaji/CJK support.
  - **Self-Documenting UI**: Hold `Ctrl` for 500ms (or click `?`) for a context-aware Keyboard Guide tailored to your current tab or edit mode.
  - **One-Hand Consecutive Paste (`Alt+V`)**: Hold `Alt`, tap `V` to cycle items, and release `Alt` to paste immediately.
- **Bidirectional CJK ↔ English Search**:
  - Type Latin letters with IME off to find CJK text: **Japanese** (`kensaku` → `検索`), **Chinese Pinyin** (`zhongwen` / `zw` → `中文`), **Korean Romaja** (`hangugeo` / `keullipbodeu` → `한국어` / `클립보드`).
  - Even if you forget to turn IME off, reverse matching still finds English items: **Japanese Kana** (`ふぃね` → `fine`, `へっぉ` → `hello`), **Korean 2-Beolsik** (`ㅗ디ㅣㅐ` → `hello`), and **Chinese Pinyin / Zhuyin** (`ㄏㄜㄌㄌㄛ` → `hello`).
  - Structured filters: `app:`, `uses:>`, `after:`, `kind:`, `len:`.
- **4-Language UI (`Auto` / `English` / `日本語` / `中文` / `한국어`) & Unified Configuration**: Switch UI language live from Settings (`Ctrl+,`), Command Palette, `~/.config/kopipe/config.toml`, or `kopipe config set ui.language ja`.
- **Fast & Native Across Desktops**:
  - **Linux (Hyprland / Omarchy first-class)**: Native Wayland `ext-data-control-v1` / `zwlr-data-control-v1` watcher, caret/cursor corner-anchored LayerShell overlay (auto-flips bottom-to-top near the bottom edge so the search bar and newest items stay next to your cursor), smart auto-paste (`Ctrl+Shift+V` for terminals, `Ctrl+V` for GUI apps), Omarchy live theme sync & bar widget.
  - **macOS**: Native `pbcopy`/`pbpaste` watcher, floating GPUI overlay, `Cmd+V` auto-paste, color picker, and LaunchAgent auto-start.
  - **Windows**: Native Win32 clipboard watcher (text, PNG/DIB images, `CF_HDROP` files, and Windows password-manager privacy flags), floating GPUI overlay corner-anchored near caret/cursor (with automatic bottom-to-top flip near the bottom edge), `SendInput` auto-paste (`Ctrl+Shift+V` for Windows Terminal / `Ctrl+V` for GUI apps), PowerShell PSReadLine history tab, Windows Dark/Light theme sync, and Registry login auto-start.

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
cargo test --workspace
./install.sh
```

---

## Keyboard Shortcuts

Hold **`Ctrl` (500ms)** anywhere in the popup (or click **`?`**) to display the context-aware Keyboard Guide.

| Shortcut | Action |
| --- | --- |
| `Enter` / `Shift+Enter` | Paste selected item / Copy only |
| `Alt+1` .. `Alt+9` | Quick paste item 1–9 |
| `Alt+V` (hold `Alt`) | One-hand cycle & release `Alt` to paste |
| `Ctrl+N` / `Ctrl+P` or `↓` / `↑` | Move selection (follows visual order when flipped bottom-to-top) |
| `Shift+↓` / `Shift+↑` | Multi-select items for batch paste or Agent Bundle |
| `Tab` / `Shift+Tab` | Switch category tab (order & visibility customizable) |
| `Ctrl+1` .. `Ctrl+9`, `0`, `-`, `=` | Jump directly to tab 1–12 (`Ctrl+5` = Timeline) |
| `Ctrl+R` | Open keyboard-only **Reader View** (`j`/`k`, `Space`/`b`, `g`/`G`, `/`, `w`, `l`, `+/-`, `y`, `e`, `q`) |
| `Ctrl+Shift+P` / `Ctrl+Space` | Open **Command Palette** |
| `Ctrl+B` | Create **Agent Context Bundle** (MCP) |
| `Ctrl+T` | Promote selected Prompt to parameterized Snippet Template |
| `Ctrl+A` | Add multi-line record (History / Snippet / Secret) |
| `Ctrl+E` / `Ctrl+Shift+E` | Inline edit (Text or Image Editor) / Open in external `$EDITOR` |
| `Ctrl+Shift+S` | Save selected item directly to a file |
| `Ctrl+Shift+O` | Grab screen text via OCR |
| `Ctrl+F` | Cycle scope (`Global` ↔ `Current App`) |
| `Ctrl+S` / `Ctrl+D` | Pin/unpin item / Move to Trash |
| `Ctrl+O` / `Ctrl+K` | Open selected URL / Pick screen color |
| `Ctrl+/` / `Ctrl+L` / `Ctrl+,` | Toggle Compact mode / Expanded preview / Settings |
| `Esc` | Close overlay / exit mode → clear search → close popup |

---

## CLI Reference

```bash
# Core (all query/mutation commands support `--json`)
kopipe daemon                               # Start background clipboard watcher & IPC server
kopipe toggle                               # Toggle GPUI overlay (bind to Super+Ctrl+V)
kopipe ui [--tab all|snippets|prompts|timeline|shell|secrets|colors|files|trash]
kopipe status [--json]                      # Show daemon status & counts
kopipe pause | resume                       # Toggle incognito mode
kopipe search <query> [--json]              # Bidirectional CJK ↔ EN search
kopipe get [id] [--json]                    # Read latest or specific clipboard item
kopipe export [id] [output] [--json]        # Export text or image item directly to a file
kopipe write <text> [--no-record] [--json]  # Write text to clipboard
kopipe pin <id> [--json]                    # Toggle pin state
kopipe shell-history [query] [--json]       # Search bash / zsh / fish / PowerShell command history
kopipe stats [--json]                       # History statistics

# Unified Configuration
kopipe config show | path | edit | reset | reload [--json]
kopipe config get <key> [--json]            # e.g. kopipe config get ui.language
kopipe config set <key> <value>             # e.g. kopipe config set ui.language ja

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
