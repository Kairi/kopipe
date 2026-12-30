# Changelog

## [Unreleased]

### Added

- **First-run interactive tutorial.** On a fresh installation (`kopipe setup` with no existing `config.toml` or `kopipe.db`), kopipe opens a skippable four-step walkthrough (`kopipe ui --welcome`, disabled in headless/CI or with `kopipe setup --no-ui`, never auto-opened on upgrades) covering language, theme, recording status, launch shortcuts, `Enter` behavior, fuzzy/CJK search, multi-select pasting into an in-window practice draft, and Simple ↔ Detailed layout preview without touching SQLite history or the OS clipboard.
- **Dedicated Keybindings settings (`Ctrl+8`) and customizable UI shortcuts.** Moved launch shortcut configuration (`shortcuts.toggle`, `shortcuts.toggle_details`) into **Settings → Keybindings** alongside Sway support (`~/.config/sway/config` managed block with backup and reload rollback), live conflict details on Hyprland/Sway, copyable setup commands for GNOME/KDE/macOS/Windows, and customizable `[keybindings]` for 12 core popup actions reflected dynamically in footer hints, the Keyboard Guide, and the Command Palette.
- **Bundles as Markdown.** On the Shared screen, press `Ctrl+M` or **Copy Markdown** to copy the reviewed bundle for an issue, a document or a chat. The copy stays out of history. `kopipe bundle export <SHARE_ID> [--out <PATH>]` writes the same Markdown to stdout or to a new file, with images in a new `images` directory beside it. `kopipe bundle list` shows your bundles and their share IDs, and `kopipe bundle revoke <ID>` stops sharing one.
- **Snippets as MCP prompts.** MCP clients can list your text snippets as prompts and fill in their placeholders. kopipe leaves out snippets that may contain a secret, and `{{clipboard}}` stays blank. Limit the prompts to some folders with `mcp.prompt_folders`, or turn them off with `mcp.expose_prompts`. A server started with `--bundle-only` never offers prompts.
- **Codex and Cursor capture.** `kopipe hook install --target codex|cursor` records prompts and responses from Codex and Cursor. The default target, `all`, now includes both. Other hooks and settings in those files stay, and a `notify` program that you already set in Codex is not replaced.
- **Automatic code detection (`ContentKind::Code`).** Shared code heuristics across capture and preview highlighting classify copied code, JSON, SQL, shebangs, Python tracebacks, Rust panics, and unified diffs as `code` so `kind:code` search and code badges work automatically while keeping URL and color priority.
- **Quick paste transforms and multi-select join modes.** Added ten contextual text transforms in the Command Palette (strip URL tracking parameters, URL encode/decode, JSON pretty/minify, Base64 encode/decode, single line, trim & dedent, and quote lines), contextual **Clean URL** and **Pretty JSON** buttons in the preview, and a five-mode join switcher (newline, comma, space, Markdown bullets, fenced code block) in the multi-selection bar for `Enter` and `Shift+Enter`.
- **Snippet keywords, inline editing, and new template variables.** Added optional snippet shortcut keywords (`;keyword` badge, strict `;prefix` filtering, exact-then-prefix search ranking), wired `Ctrl+E` to edit existing snippets in place while preserving ID, folder, image, and keyword, and added `{{uuid}}`, relative date offsets (`{{date:+1d}}`, `{{date:-7d}}`, `{{date:+2w}}`, `{{date:+1d:%Y/%m/%d}}`), and weekday tokens (`%a`, `%A`).
- **Optional rich text (HTML) preservation.** Opt-in `features.rich_text` (default `false`, configurable in **Settings → Features** or `kopipe config set features.rich_text true`) stores `text/html` up to 512 KiB alongside plain text on Linux, macOS, and Windows (dropping HTML if only the markup contains a secret). `Enter` continues to paste plain text, while clips with stored HTML offer **Paste Rich** (plain fallback for terminals) and **Paste Markdown** in the preview and Command Palette.

### Changed

- `kopipe setup` no longer counts an `unbind` line as a use of the key.

## [1.3.0] - 2026-12-29

### Added

- **OS Keyring protection for Secret Vault keys.** Added `privacy.vault_key_storage = "auto" | "keyring" | "file"` (default `"auto"`, configurable in Settings `Ctrl+,` → **Privacy** `Ctrl+3`). Uses native macOS Keychain, Windows Credential Manager, and pure-Rust Linux Secret Service (zero `libdbus` C dependency), auto-migrating legacy `vault.key` with byte-for-byte readback verification while falling back to a `0600` file on headless Linux (`"keyring"` fails closed). Added `kopipe secret key-status`, `export-key`, `import-key --stdin|--value`, `migrate-key --to auto|keyring|file`, and Vault key diagnostics in `kopipe doctor`.
- **Application-layer E2EE for Tailscale Sync (Protocol v2) & Relay-Only Hub.** Upgraded Tailscale Sync to `/api/v2/sync/*` with mandatory end-to-end encryption (AES-256-GCM + HKDF-SHA256 + keyed BLAKE3 blob wire IDs, AAD-bound event envelopes) backed by a shared Sync Key (`kopipe-sk1:...`) stored in OS Keyring / `0600` `sync.key` (never in `config.toml`). Added `kopipe sync key status|export|import|generate`, `kopipe sync init --hub --relay-only`, `kopipe sync init --client <host> --key-stdin`, `kopipe sync serve --relay-only`, Settings UI controls (`Encrypted Relay-Only Hub` toggle & `E2EE v2` key badge), and HTTP `426 Upgrade Required` rejection of legacy plaintext `/api/v1/sync/*`. In relay-only mode, a Hub holds no Sync Key and relays opaque encrypted envelopes and blobs without decrypting or indexing local history. A relay-only Hub cannot read contents or images. It can see machine names and IDs, item types, times, sizes, which events concern the same clip, snippet or bundle, and which of them were permanently deleted. Permanent deletion also drops the item's encrypted events from the relay, but encrypted images stay there until the relay needs the space or you run `kopipe sync reset-relay`. Added `kopipe sync reset-relay` for use after a Sync Key change. Other machines receive bundle drafts and published versions separately, so a shared ID keeps showing the version you published. A stopped share, a deleted snippet or bundle, or a permanently deleted clip does not come back from a machine that was offline. Turning off a type under Sync stops this machine from sending or keeping that type, while a Hub still passes on what other machines send. After turning it on again, run `kopipe sync now --backfill` on the machine that has the items.
- **Tailscale offline-first sync.** Sync clipboard history, snippets, bundles, and shell history across machines in your Tailscale tailnet using an Atuin-inspired append-only `sync_events` log (`kopipe sync init --hub|--client`, `kopipe sync status`, `kopipe sync peers`, `kopipe sync now [--backfill]`, `kopipe sync serve`). Local operations write to SQLite first and work normally while offline. Secret Vault entries are never synced.
- **Tailscale Streamable HTTP MCP server.** Expose kopipe's MCP server over stateless Streamable HTTP (`POST /mcp`, `DELETE /mcp`, `GET /health`) bound to your Tailscale IP by default (`kopipe mcp serve`, `kopipe mcp print-config --tailscale`, `mcp.tailscale_enabled`). Supports `Transfer-Encoding: chunked`, Bearer auth, `--read-only` / `--bundle-only` modes, and unconditionally disables `secret_list` and `secret_get` for remote clients.
- **Multi-machine search and UI.** Filter clips by origin machine with `host:<name>`, see a subtle `@hostname` badge on clips synced from another machine, trigger **Sync now** from the Command Palette (`Ctrl+Shift+P` / `Ctrl+Space`), inspect a live **Sync Status** dashboard in Settings (`Ctrl+,` → **Sync** `Ctrl+7`) showing this machine's Client/Hub role, synced machines with last-sync timestamps, and visible Tailscale peers (also exposed in `kopipe sync status`), and configure Tailscale Sync and Tailscale HTTP MCP (`Ctrl+5`) in all four UI languages.
- **Set up sync from Settings.** Open **Sync** (`Ctrl+,`, then `Ctrl+7`) on two computers in your Tailscale network, choose the other computer and its role (hub, client or relay only), and compare a six-digit number on both screens. kopipe creates and shares the Sync Key and starts syncing. The screen also shows which computers sync, when each last synced, and what needs attention.
- **Notes-only bundle sharing.** Review and share bundles that contain task notes (`name`, `tried`, `next`) without requiring attached clips.
- **Emacs editing keybindings.** Move and edit inside text editors and forms with Emacs shortcuts (`Ctrl+A`/`E`, `Ctrl+F`/`B`/`N`/`P`, `Alt+F`/`B`, `Alt+<`/`>`, `Ctrl+D`/`H`, `Ctrl+K`/`U`/`W`, `Alt+Backspace`/`Alt+D`, `Ctrl+Y`, `Ctrl+/`/`Ctrl+_`, `Ctrl+Shift+Z`) backed by an in-memory kill buffer that leaves the OS clipboard untouched.
- **Sync log compaction and diagnostics.** Added `sync.max_sync_events` (default `10000`) and `sync.event_retention_days` (default `30`) with watermark-safe compaction that protects unsynced local client events, plus Tailscale, Sync, and Tailscale HTTP MCP checks in `kopipe doctor`.
- **Direct Edit hint in Mini UI.** Surfaced a clickable `Ctrl+E` (Edit) hint in the Mini UI footer across all four languages without overflowing narrow windows.
- **Development workflow commands.** Added `just` workflows (`just check`, `just test`, `just test-ui`, `just screenshot`, `just sync`, `just docs`, `just lint`, `just verify`), shortcut doc sync from Rust bindings, and Linux GPUI screenshot regression checks.

### Security

- **Web pages can't call the network servers.** The MCP, sync and setup servers refuse requests that a browser sends for a web page, and each handles at most 32 requests at a time.
- **Lasting secret approvals stay with one agent.** Approvals for a session, for 15 minutes or for one command now apply only to the `kopipe mcp` process that asked. Another agent that gives the same name has to ask again.
- **Allow rules ignore the name an agent gives.** `mcp.secret_allow_rules` now matches only a secret's label and type. Any agent could give an allowed name and read secrets without approval. Rules that name an agent no longer have an effect.
- **A relay has a storage limit for images.** A relay-only Hub keeps up to 5 GiB of encrypted images and then deletes the oldest ones. Change it in Settings → **Sync** or with `sync.max_relay_bytes` (`0` = unlimited).
- **Private config from the first byte.** `config.toml` can hold access tokens, so on Linux and macOS its temporary file is now created with `0600` and removed if saving fails.
- **Installers stop when a download can't be checked.** `install.sh` and `install.ps1` no longer install a release whose SHA-256 file is missing.

### Changed

- **Higher default history capacity and presets.** Raised `history.max_history_items` default from `1,000` to `10,000` and updated Settings presets to `5k / 10k / 25k / 50k` (while preserving legacy or custom config values cleanly).
- **Large-history search scaling (4–9× faster at 50k items).** Added SQLite `history_meta` revision/nonce triggers with a bounded handle-free in-memory search snapshot cache, zero-allocation ASCII fast paths, and SQL filter pushdown — cutting 50,000-row search latency from 34–60 ms down to 4.3–14.3 ms (10k rows in 1.0–3.0 ms; 5k rows in 0.6–1.6 ms) with zero change to CJK/Romaji/Pinyin/Zhuyin/Hangul ranking.
- **Lock-free daemon Tailscale sync I/O.** Detached `Mutex<Store>` from sync HTTP and blob transfers so clipboard capture and IPC stay responsive during slow or stalled network sync cycles.
- **Consistent top-to-bottom popup layout.** Removed bottom-edge layout and arrow-key inversion (`BottomToTop`) so search, tabs, list order, and `↑` / `↓` navigation always run top-to-bottom while keeping screen-edge coordinate placement.
- **Extended Ctrl-hold Keyboard Guide delay.** Raised the hold threshold from `500 ms` to `850 ms` to prevent accidental guide popups before typing a `Ctrl+...` shortcut.
- **Smarter bundle candidate suggestions.** Added shared directory / shell `cwd` matching (`Same folder`), 1-minute bucketed proximity & multi-signal ranking, and noise/duplicate suppression (keeping trivial shell commands like `ls`/`pwd` searchable without crowding suggestions).
- **Modular codebase and shared fast test loop.** Split all 11 >1,000-line Rust files across `kopipe-core`, `kopipe-store`, `kopipe-cli`, and `kopipe-ui` into focused submodules, consolidated 50 duplicated UI `L10n` calls, hardened `scripts/docs.py`, and unified `just verify` and 3-OS CI onto the shared `fast` profile parallel runner.

- **Settings UX overhaul.** Added `/` cross-section search across all seven Settings sections (`Ctrl+1`–`Ctrl+7`), `←` / `→` option stepping and tab reordering, 1-click segmented pills, and live reload of Sync Hub and Tailscale HTTP MCP workers inside `kopipe daemon` without restarting the daemon.
- **Cross-OS Tailscale CLI lookup and timeouts.** `kopipe-platform` now falls back to standard Tailscale binary locations on macOS (`/Applications/Tailscale.app/Contents/MacOS/Tailscale`, Homebrew), Windows (`%ProgramFiles%\Tailscale\tailscale.exe`, `%LOCALAPPDATA%`), and Linux, with a 4-second timeout to prevent hangs.
- **HTTP request hardening.** Bounded request-line bytes, header-line bytes, and header count in `http_util`, added `Transfer-Encoding: chunked` request/response decoding, and returned compliant status codes (`405` with `Allow` on `GET /mcp`, `415` on bad `Content-Type`, `400` on malformed JSON/empty batch, `401` with `WWW-Authenticate: Bearer`, `413`/`431` on oversized inputs).

### Fixed

- **Reviewed sync and search fixes.** Using a clip or snippet no longer hides an edit made on another machine. Moving snippets between folders and clearing unpinned history now sync. A clip whose URL changed drops the old page title. `after:today` and `after:yesterday` start at local midnight instead of 24 or 48 hours ago. Clips with equal times keep one order in every search. Compacting shell history no longer loses commands recorded at the same moment.
- **Mini ↔ Full transition layout glitch.** Concealed interim frames while asynchronous Wayland/Hyprland/X11 window resizes settle (with target-size breakpoints and a crisp fade-in honoring `reduce_motion`) so tabs and the 2-pane preview never flash crushed.
- **Modal conflicts, focus restoration, and startup typing.** Prevented `Ctrl+,` from stacking Settings behind Reader or clobbering active editors, guarded Command Palette / confirmation modals against leaking background pin/URL/undo actions, restored search focus after closing Image Lightbox, and synced first-character input when initial history finishes loading.
- **DST-safe date filters, tall-capture OCR tiling, and >4 MiB shell log compaction.** Used per-timestamp local timezone conversion (`localtime_r`/`mktime` on Unix, Win32 TZ APIs on Windows) for `after:`/`before:` dates and list date separators, split tall scrolling screenshots along quiet horizontal gutters to preserve full 2× OCR resolution, and compacted `shell_history.jsonl` past 4 MiB with deduplicated frequency counts.
- **Exact history-event purging.** `purge_history_sync_events` now validates parsed JSON payloads instead of substring matching and preserves `sync_watermarks` so per-host sequence numbers never regress.
- **Windows bundle test cleanup.** Dropped the SQLite store before removing the temporary directory in `notes_only_bundle_without_entries_can_be_shared_and_read` to fix Windows file-lock failures (`os error 32`).
- **Non-Linux workspace builds and shell safety.** Kept Wayland dependencies out of non-Linux checks, fixed Bash completion quoting for spaces and globs, and enforced ShellCheck and Clippy (`-D warnings`) in CI.

## [1.2.0] - 2026-12-27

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
- `PageUp` and `PageDown` move 10 rows.
- Romaji without the doubled n finds kanji too, such as `kinyou` for 金曜.
- An empty Favorites or AI tab says how to fill it.
- Settings, the image editor, Reader View and the command palette are fully translated into Japanese, Chinese and Korean.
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
