# Changelog

## [1.0.0] - 2026-12-19

### Added
- **Unified Configuration System**: Single Source of Truth at `~/.config/kopipe/config.toml` editable via GPUI Settings View (`Ctrl+,`), CLI (`kopipe config show|path|get|set|edit|reset|reload`), or direct file editing with automatic live reload across daemon and resident UI.
- **Tab & Feature Customization**: Enable/disable and reorder overlay tabs (`All`, `Pinned`, `Snippets`, `Text`, `Images`, `Links`, `Files`, `Shell`, `Colors`, `Secrets`) and toggle features (`romaji_search`, `auto_paste`, `shell_history`, `recent_files`, `color_picker`, `image_editor`).
- **Secret Vault & Permissioned MCP Access**:
  - Automatic detection of API keys, tokens, JWTs, PEM private keys, and env secrets into an isolated `secrets` SQLite table (`0600`) with configurable TTL and masked UI `Secrets` tab.
  - Hybrid MCP Permission model (`ask` / `allow_session` / `deny` + pre-approved rules) with Just-in-Time GPUI approval prompt (**Allow Once / Allow Session / Deny**) and persistent audit logs (`kopipe secret audit`).
- **Agent-First CLI (`--json`) & Official Agent Skill**:
  - Global `--json` output across CLI commands plus full MCP parity (`kopipe get`, `kopipe write`, `kopipe pin`, `kopipe shell-history`, `kopipe secret get`).
  - Zero-knowledge secret execution (`kopipe secret exec --env KEY=<id> -- <cmd>`) injecting approved secrets directly into child processes without exposing plaintext to LLM context.
  - Official `skills/kopipe/SKILL.md` for zero-token-overhead agent usage (`npx skills add Kairi/kopipe`).
- **CJK Romanized Search (Japanese + Chinese + Korean)**:
  - Expanded incremental romanized search to support Japanese Romaji (`kensaku` → `検索`), Chinese Pinyin full & initials (`zhongwen` / `zw` → `中文`), and Korean Hangul Revised Romanization (`hangugeo` / `keullipbodeu` → `한국어` / `클립보드`).
- **Expanded Agentic MCP (`kopipe mcp`)**:
  - Added `secret_list`, `secret_get`, `shell_history_search`, `snippet_delete`, and `clipboard_pin` (11 tools total).
  - Added `kopipe mcp install --target claude|antigravity|cursor|codex|all` for one-command agent registration.
- **Cross-Platform Abstraction & macOS Parity**:
  - New `kopipe-platform` facade crate and `kopipe-platform-macos` backend (`pbcopy`/`pbpaste`, `osascript` window context & `Cmd+V` auto-paste, color picker, LaunchAgent, GPUI floating overlay).
  - GitHub Actions CI (`ci.yml`) and multi-platform release builds (`release.yml`) for Linux and macOS.
- **Streamlined Installation & Onboarding**:
  - `install.sh` one-liner installer (GitHub Releases + local cargo fallback).
  - `kopipe setup` (config, completions, systemd/LaunchAgent, Hyprland bindings, optional `--mcp`) and `kopipe doctor`.
  - Root `manifest.json` enabling one-command Omarchy plugin installation (`omarchy plugin add https://github.com/Kairi/kopipe.git --enable`).
