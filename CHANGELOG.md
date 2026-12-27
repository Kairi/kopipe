# Changelog

## Unreleased

- `kinyou` finds 金曜. Romaji without the doubled n now matches readings such as きんよう and ほんやく.
- Opening the details, or going back, keeps a few rows above the chosen one on the screen.
- An empty Favorites or AI tab says how to fill it.
- `PageUp` and `PageDown` move 10 rows.
- Labels in the command palette, reader, Events and bundles follow the chosen language.

## [1.2.0]

### Before you upgrade

- Quit kopipe and back up its data folder. The first start encrypts the values in the Vault, and v1.1.0 cannot read them afterwards. Then back up `vault.key`, which is beside `config.toml`.
- `Ctrl+5` now opens Later, `Ctrl+6` Events (formerly Timeline) and `Ctrl+7` Bin (formerly Trash). `Ctrl+Shift` plus a number opens the tabs of the second row. These replace `Ctrl+8`, `Ctrl+9`, `Ctrl+0`, `Ctrl+-` and `Ctrl+=`.
- `clipboard_get_bundle` and `kopipe bundle get` need a share ID. Older bundles become private drafts.
- `kopipe` commands that delete an unknown secret or snippet now fail.
- If you pasted the output of `kopipe shell-init` into a profile, run it again.

### New

- **Simple window.** kopipe opens with a search field and your newest copies. `Space` switches to the detailed window and `kopipe toggle --details` starts there. `↑` from the newest copy brings out Later and Favorites.
- **One-hand paste.** On Hyprland, hold `Super+Ctrl` and press `V` until the clip you want is selected. Release the keys to paste it.
- **Select many.** Pick rows with `Ctrl+X`, also from different searches. Paste them in numbered order, or delete, pin, move, open and save them together.
- **Search everything.** A search covers the whole history, the text inside images and the page titles of copied links. Japanese, Chinese and Korean text is found by its reading and while you still type with an input method.
- **Links.** Copied links show their title, description and picture. `Ctrl+O` opens them. Turn the lookup off with **Look Up Copied Links** in the settings.
- **Later.** Write a reply with `Ctrl+Shift+A`, insert earlier clips with `Ctrl+K` and keep it until you need it.
- **Snippet folders.** Switch with `←` and `→`, move snippets with `Ctrl+M`.
- **Drag images** from kopipe into another app on Wayland and macOS.
- **Private bundles.** Collect clips and notes, review them, then share a fixed version with an AI agent by ID.

### Better

- The detailed window shows one line per clip with larger text, both rows of tabs and the main keys. Hold `Ctrl` to see all keys.
- The popup closes when you move to another window, unless you are editing something.
- Settings, the image editor and Reader View are fully translated into Japanese, Chinese and Korean.
- Vault values are encrypted. Deleted text and secrets no longer stay in unused parts of the database.
- Edits in an external editor update the clip on each save. Drafts ask before they are closed.
- `kopipe status` and `kopipe doctor` tell you when recording has stopped, and why.
- The Linux release runs on Ubuntu 24.04 and later.

### Fixed

- Source code that mentions a token or a password stays in the history. It no longer goes to the Vault.
- Clicks and keys no longer reach the list behind the settings, Reader View or an enlarged image. Some pasted a clip by mistake.
- `config.toml` is never overwritten when it has a typo or was edited by hand.
- Terminals such as Rex Rune get the right paste key without a setting.
- On macOS, Japanese and other non-ASCII text pastes correctly when kopipe starts at login. A copy is no longer missed when an app writes it slowly.
- On Windows, pasting with `Alt+1` to `Alt+9` waits until you release the keys. Opening a copied URL no longer runs text after an `&`.
- A text that you deleted is recorded when you copy it again.
- Searching for a very long word no longer freezes or crashes kopipe.
- The zsh and fish hooks leave out commands typed after a space.
- The MCP server respects the shell history setting and hides snippets that hold secrets.

## [1.1.0] - 2026-12-21

### Added
- **Keyboard-Only Reader View (`Ctrl+R`)**: Full-window long-text reading mode for clipboard items, prompts, snippets, shell commands, and OCR text with `j`/`k`/`↑`/`↓` scrolling, `Space`/`b` paging, `g`/`G` top/bottom jump, `/` in-text search with `n`/`N` match navigation, `w` wrap toggle, `l` line numbers, `+`/`-` font size, `y` copy, `Enter` paste, `e` inline edit, and `q`/`Esc` close.
- **Command Palette (`Ctrl+Shift+P` / `Ctrl+Space`)**: Searchable overlay (with Romaji/CJK support) to trigger actions, jump to any tab, toggle recording, or switch UI language immediately.
- **4-Language UI Support (`Auto` / `English` / `日本語` / `中文` / `한국어`)**: Live-preview language switcher in Settings (`Ctrl+,`), Command Palette, and `kopipe config set ui.language <code|auto>`.
- **Bidirectional CJK ↔ English Search**: Reverse IME-on matching for Japanese Kana (`ふぃね` → `fine`, `へっぉ` → `hello`), Korean 2-Beolsik (`ㅗ디ㅣㅐ` → `hello`), and Chinese Pinyin / Taiwan Zhuyin (`ㄘㄍㄠㄠㄟ` → `hello`), plus structured filters (`app:`, `uses:>`, `after:`, `kind:`, `len:`).
- **Shared Context Bus for Coding Agents**:
  - **Agent Context Bundles (`Ctrl+B`)** with MCP `clipboard_get_bundle` / `clipboard_create_bundle`.
  - **Unified Timeline Tab (`Ctrl+5`)** correlating Clipboard × AI Prompts × Shell History.
  - **Prompt → Template Promotion (`Ctrl+T`)** auto-extracting `{{url}}` / `{{file}}` placeholders.
  - **Expanded JIT Secret Vault Approvals**: Added `Allow 15m` and `Allow Command` scopes alongside `Allow Once`, `Allow Session`, and `Deny`.
- **Self-Explanatory UI & Power UX**:
  - Context-aware **Ctrl-hold (500ms) Keyboard Guide** tailored to the active tab and edit mode (with combo-key cancellation), replacing the permanent bottom keycap bar.
  - **One-Hand Consecutive Paste (`Alt+V`)**, **Multi-line Add Record (`Ctrl+A`)**, **Screen OCR Grab (`Ctrl+Shift+O`)**, background screenshot OCR + sensitive blur guard, image resize/format/quality controls, and `Trash` tab recovery.
- **3-OS CI & Headless GPUI UI Tests**: 79 automated tests across 9 crates (including 11 `kopipe-ui` headless GPUI tests) plus live UI smoke screenshots on Linux, macOS, and Windows.

## [1.0.0] - 2026-12-20

### Added
- **Unified Configuration System**: Single Source of Truth at `~/.config/kopipe/config.toml` editable via GPUI Settings View (`Ctrl+,`), CLI (`kopipe config show|path|get|set|edit|reset|reload`), or direct file editing with automatic live reload across daemon and resident UI.
- **Tab & Feature Customization**: Enable/disable and reorder overlay tabs (`All`, `Pinned`, `Snippets`, `Prompts`, `Text`, `Images`, `Links`, `Files`, `Shell`, `Colors`, `Secrets`), jump directly with `Ctrl+1`..`Ctrl+9`, and toggle features (`romaji_search`, `auto_paste`, `shell_history`, `recent_files`, `color_picker`, `image_editor`).
- **Prompts Tab, Direct File Export & Upgraded Editor**:
  - Dedicated `Prompts` tab for captured AI coding agent prompts and responses.
  - Export clipboard items (text or images) directly to files from both UI and CLI (`kopipe export [id] [output]`).
  - Upgraded inline `Ctrl+E` text & image editor (Crop, Arrow, Highlight, Mosaic, Resize, JPEG/WebP export).
- **Caret-Anchored Frosted Glass Overlay**:
  - Opens popup at the active text caret via AT-SPI2 (with cursor fallback) on Linux, plus translucent frosted-glass rendering paired with Hyprland blur.
- **Secret Vault & Permissioned MCP Access**:
  - Automatic detection of API keys, tokens, JWTs, PEM private keys, and env secrets into an isolated `secrets` SQLite table (`0600`) with configurable TTL and masked UI `Secrets` tab.
  - Hybrid MCP Permission model (`ask` / `allow_session` / `deny` + pre-approved rules) with Just-in-Time GPUI approval prompt (**Allow Once / Allow Session / Deny**) and persistent audit logs (`kopipe secret audit`).
- **Agent-First CLI (`--json`) & Official Agent Skill**:
  - Global `--json` output across CLI commands plus full MCP parity (`kopipe get`, `kopipe write`, `kopipe pin`, `kopipe shell-history`, `kopipe secret get`, `kopipe export`).
  - Zero-knowledge secret execution (`kopipe secret exec --env KEY=<id> -- <cmd>`) injecting approved secrets directly into child processes without exposing plaintext to LLM context.
  - Official `skills/kopipe/SKILL.md` for zero-token-overhead agent usage (`npx skills add Kairi/kopipe`).
- **CJK Romanized Search (Japanese + Chinese + Korean)**:
  - Expanded incremental romanized search to support Japanese Romaji (`kensaku` → `検索`), Chinese Pinyin full & initials (`zhongwen` / `zw` → `中文`), and Korean Hangul Revised Romanization (`hangugeo` / `keullipbodeu` → `한국어` / `클립보드`).
- **Expanded Agentic MCP (`kopipe mcp`) & Auto-Capture Hooks**:
  - Added `secret_list`, `secret_get`, `shell_history_search`, `snippet_delete`, and `clipboard_pin` (11 tools total).
  - Added `kopipe mcp install --target claude|antigravity|cursor|codex|all` and `kopipe hook install --target all|claude|antigravity`.
- **Cross-Platform Support (Linux, macOS, & Windows)**:
  - `kopipe-platform` facade crate with native backends for Linux (Wayland / Hyprland / Omarchy), macOS (`pbcopy`/`pbpaste`, `osascript`, LaunchAgent), and Windows (Win32 clipboard watcher, `CF_HDROP`, password-manager privacy flags, `SendInput` auto-paste, PowerShell PSReadLine history, Registry startup).
  - GitHub Actions CI (`ci.yml`) with GPUI headless UI tests and 3-OS UI smoke checks, plus multi-platform release builds (`release.yml`) for Linux (`x86_64` / `aarch64`), macOS (`aarch64` / `x86_64`), and Windows (`x86_64`).
- **Streamlined Installation & Onboarding**:
  - One-liner installers (`install.sh` for Linux/macOS and `install.ps1` for Windows) with SHA-256 checksum verification and local cargo fallback.
  - `kopipe setup` (config, completions, systemd/LaunchAgent/Windows startup, validated Hyprland bindings with automatic rollback on config/reload errors, optional `--mcp`) and `kopipe doctor`.
  - Root `manifest.json` enabling one-command Omarchy plugin installation (`omarchy plugin add https://github.com/Kairi/kopipe.git --enable`).
