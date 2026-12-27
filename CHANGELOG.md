# Changelog

## Unreleased

- Open the new simple window, which shows a search field and the newest copies. Press `Space` to switch to the detailed window and back. While you type a search, press `↓` first.
- Skip the simple window with `kopipe toggle --details`. On Hyprland, `kopipe setup` binds it to `Super+Ctrl+Shift+V` if the key is free.
- Hold the keys of the shortcut and press its letter again to step through the newest copies. On Hyprland, hold `Super+Ctrl` and press `V` until the clip you want is selected. Release the keys to paste it, or press `Esc` to cancel. Add `Shift` to step back.
- Close the popup when another window takes the focus. It stays open while you edit, change settings, build a bundle, answer a secret request or drag a picture to another app.
- Make the detailed window easier to read. Each clip takes one line with larger text, the selected row has a clear colour and an outline, and the main keys are shown at the bottom. Hold `Alt` to see the tab letters and row numbers. The **…** button lists every action, including the ones that had small icons before.
- Show part of the text or the picture of the selected clip in the simple window when a search leaves four rows or fewer. A line marks where yesterday's copies begin, counted from midnight.
- Name images by their size in your language. Show no source instead of an unknown one, and call text from MCP tools **AI agent**.
- Make the simple window easier to read. The selected row has a clear colour and an outline in every theme, the text and icons are larger, the titles start at the same place, and each key has a frame.
- Select any rows with `Ctrl+X`, also from different searches. `Alt+Enter`, `Ctrl+click`, `Shift+click` and `Shift+↑` / `Shift+↓` also select. A bar below the list shows the keys that act on the selection.
- Paste selected text, images and files one after another in numbered order. Delete, restore, pin, open, bundle, move or save all selected rows at once. One `Ctrl+Z` brings back every deleted row.
- Look up the page title, description and picture of each copied link, so that a search finds them. kopipe does not open local addresses, text from AI tools or links that look like a sign-in, password reset or unsubscribe link. `Ctrl+I` looks up a link now. Turn the feature off with **Look Up Copied Links** in the settings or `features.link_prefetch`.
- Show links as a card with the site, a readable address and **Open in browser** (`Ctrl+O`).
- Read the text in every saved image with Tesseract, so that a search finds it. `kopipe doctor` lists the installed languages and shows how to add one.
- Sort snippets into folders. Switch folders with `←` and `→`, and move the selected snippets with `Ctrl+M`.
- Drag images out of the list, the preview, Recent Files or the image editor into another app on Wayland and macOS.
- Fit tall and wide images into the image editor and the previews.
- Paste into installed Linux terminals, such as Rex Rune, without adding them to `terminal_apps`. kopipe reads from the desktop file of an app whether it is a terminal. Unknown terminals got `Ctrl+V`, which pastes nothing and leaves `^[[200~` in a shell with the next paste.
- Keep the list still behind Reader View, an enlarged image and the command palette. Keys such as `Tab` and `Alt+V` moved it unseen, and the next key then acted on another clip.
- Keep the cursor on the same clip when `Ctrl+Z` brings back a deleted one.
- Make `Ctrl+D`, `Ctrl+S` and `Ctrl+O` work in Events, and show link cards there. Scroll the settings to the card that the arrow keys select.
- Keep all 14 tabs visible in two rows. Use `Ctrl+1` through `Ctrl+7` for the top row and add `Shift` for the bottom row. Press `Alt` plus the first letter of the English tab name in any language. Hold `Ctrl` to see both shortcuts. Tab IDs and custom orders stay the same.
- In the default layout, `Ctrl+5` now opens Later, `Ctrl+6` opens Events (formerly Timeline) and `Ctrl+7` opens Bin (formerly Trash). The lower row replaces the old `Ctrl+8`, `Ctrl+9`, `Ctrl+0`, `Ctrl+-` and `Ctrl+=` shortcuts.

- Open kopipe as a focused floating window on Hyprland with Lua window rules so Superwhisper can paste into the editor. Hide the Hyprbars title bar on the popup. Send the saved item back to its original window with Hyprland’s Lua shortcut dispatcher.
- Save a reply in Later with `Ctrl+Shift+A` and `Ctrl+S`. Open it with `Alt+L` or `Ctrl+Shift+L`. Searching History also finds saved replies.
- Press `Ctrl+K` while editing to insert text from history at the cursor. Use `Ctrl+N` and `Ctrl+P` in the search results and in Saved bundles.
- Show unsaved changes and ask before pasting an edit once. Save an existing text clip without pasting with `Ctrl+Alt+S`.
- Apply external editor saves to the same clip while the editor stays open. Show the recovery file if a conflict or privacy check prevents saving.
- Accept `Ctrl+Shift+V` and `Shift+Insert` in Linux and Windows text inputs. Center the popup when following the caret or pointer would put it off screen.
- Load recent history, pins and notes by ID. Search large histories without decoding full records for every nonmatch. Add a repeatable history benchmark and speed up local test runs.
- Ask before closing a changed draft with `kopipe toggle`. Show the copy action on editor buttons when automatic pasting is off.
- Keep the newest clip when timestamps tie at the history limit. Handle very large retention settings, invalid secret lifetimes and arrows on small images safely.
- Open text clips at the first search hit with `Ctrl+R`. Move to the next or previous matching line with `n` or `N`.
- Browse clips by last use even with many pins. Enable **Show pinned clips first** in **Tabs & Layout** to keep pins above the other clips.
- Clear a search with no matches from the results panel. In Snippets, `Ctrl+Shift+A` creates a snippet even while searching.
- Find katakana by typing hiragana and the other way round, so `すまほ` finds `スマホ`. This also works in Vault search and with romaji search off.
- Find kanji by their reading in kana, so `ほぞん` finds `保存`. A part of the reading is enough, and `写真をほぞん` also works.
- Find numbers and letters that a Japanese input method shows in full width, so `１２がつ` finds `12月`.
- Find Chinese text in the other script, so `剪贴簿` finds `剪貼簿` and `账号` finds `帳號`. This also works in Vault search and with romaji search off.
- Find Chinese text by more pinyin spellings, so `zhg` finds `中国` and `celue` finds `策略`. Before, only `zg` and `celve` did.
- Find Chinese text by its Zhuyin, so `ㄓㄨㄥㄨㄣˊ` finds `中文`. The same keys without an input method (`5j/ jp6`) also work.
- Find Korean text before a syllable is complete, so `검ㅅ` finds `검색`. The first consonants (`ㄱㅅ`) and the keys without an input method (`rjator`) also work. Spaces between Korean words make no difference.
- Change the list with each key that you press in an input method, before you confirm the word. This works in every search field.
- Search for a very long word or many repeated letters, such as a pasted token or `hahahahahaha`, without freezing or crashing.
- Find commands in the command palette by more Chinese and Korean words in those display languages.
- Use an installed Chinese font when the display language is Chinese. Before, the characters had their Japanese shapes.
- Read simplified and traditional Chinese in images when the display language is Chinese and both `chi_sim` and `chi_tra` are installed. Miss fewer words in images with Korean text.
- On Windows, open a copied URL or `config.toml` without `cmd`, which ran any text after an `&`.
- Stop keeping an extra copy of every copied or edited text in the database. Existing copies are cleared on upgrade. History, snippets and the Vault stay.
- Read `after:YYYY-MM-DD` and `before:YYYY-MM-DD` as local dates instead of UTC. Search all Vault entries, not only the newest 200.
- Keep a clip that is pinned while history is being cleared.
- Keep `config.toml` unchanged when it has a syntax error, and show the error instead of saving defaults over it.
- On macOS, open the external editor with `Ctrl+Shift+E` while editing text.
- Keep unsaved inline edits when the external editor closes without changes. If an edit cannot be saved, keep its file and show the path.
- Give every image export its own file name, save in the selected format and ask before `Esc` discards image edits.
- Paste the original image from the timeline buttons. Clicking a row clears the previous Shift selection.
- Keep a secret request on screen when the decision could not be sent.
- Keep recording off when kopipe starts with an invalid `config.toml`, and skip agent capture until it is fixed.
- `kopipe hook install` leaves agent settings it cannot read unchanged and no longer adds duplicate hooks.
- **Compatibility change:** `kopipe` commands that delete an unknown secret or snippet now fail. An unconfirmed pin, clear or snippet change is reported instead of being applied twice.
- `kopipe secret exec` always shows the command in the approval prompt, also with `--reason`.
- `kopipe pick-color` adds one history entry, and `kopipe ocr` removes its screenshot when OCR fails.
- Record multi-word commands from the PowerShell hook. Leave out fish commands typed after a space, and stop the bash hook from logging the previous session's last command in a new terminal. Run `kopipe shell-init` again if you pasted its output into a profile.
- On Windows, upgrade while kopipe is running and paste files copied from network shares.
- Dim the Omarchy bar icon when recording has failed.
- Keep the existing Unix executable if a replacement cannot start. Build both Linux release archives on Ubuntu 24.04.
- Recognize Sway windows for app exclusions, source search and terminal paste when the session socket is available.
- Reach all loaded rows of long snippet, command, file, timeline and Vault lists by keyboard.
- Accept Vault values through `kopipe secret add --stdin`. Skip recognized Vault input commands in shell history and keep exact copies of active manual entries out of ordinary clipboard history.
- Configure opening shortcuts on standard Hyprland Lua setups, distinguish a stopped recorder from a running daemon and show how to recover.
- Use Ctrl+A to replace a bundle search on macOS as well as Linux and Windows.
- Search the full saved clipboard history, keep the selected result stable and paste multiple text clips in numbered order.
- Save private task bundles with notes and suggestions, review text and images, then share a fixed version by ID. Reopen, update or revoke without altering the source clips.
- **Compatibility change** — `clipboard_get_bundle` and `kopipe bundle get` require a share ID. Older bundles become private drafts. Recheck MCP client configuration and use `--bundle-only` for reviewed shares.
- Paste from Bin without restoring, restore separately and confirm permanent deletion. Clean up deleted records during migration.
- Navigate snippet choices and masked Vault forms by keyboard. Preserve work on clipboard failures and avoid replaying uncertain edits.
- Improve narrow windows, older results, local URL previews, OS language detection, clipboard monitoring and Windows image handling.
- Try two copies in the English or Japanese website demo and follow the first paste on your own desktop.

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
