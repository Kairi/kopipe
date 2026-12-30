# kopipe

[![CI](https://github.com/Kairi/kopipe/actions/workflows/ci.yml/badge.svg)](https://github.com/Kairi/kopipe/actions/workflows/ci.yml)
[Try the AI chat demo](https://kairi.github.io/kopipe/#handoff) · [日本語で試す](https://kairi.github.io/kopipe/ja.html#handoff) · [Manual](https://kairi.github.io/kopipe/manual.html) · [日本語ガイド](https://kairi.github.io/kopipe/guide-ja.html)

**Bring your AI agent up to speed with the clips you already copied.**

Copy the code, then the error log. Open kopipe in your chat draft. With the log highlighted and the code just below, press `Shift+↓` once. Check both rows, then press `Enter` in kopipe to paste. Review your draft before sending. [Try the example](https://kairi.github.io/kopipe/functions.html#chat) without giving your agent access to your clipboard history.

<p align="center">
  <a href="https://kairi.github.io/kopipe/#handoff"><img src="site/assets/share-en.png" width="940" alt="Pick the failed test and the code from clipboard history to ask why the shipping fee is missing" /></a>
</p>

Write a reply in **Later** and [insert earlier clips](https://kairi.github.io/kopipe/functions.html#paste-later) without changing the clipboard. Search History to find copies and saved replies together.

For larger tasks, collect clips and notes in a private bundle and share a reviewed version by ID over MCP or CLI. See how to connect [Codex](https://kairi.github.io/kopipe/manual.html#mcp-codex), [Claude Code](https://kairi.github.io/kopipe/manual.html#mcp-claude), [Cursor](https://kairi.github.io/kopipe/manual.html#mcp-cursor) or [Antigravity](https://kairi.github.io/kopipe/manual.html#mcp-antigravity).

**KOPIPE** is the romanized form of コピペ, Japanese shorthand for copy and paste. Read it as **KO pipe** and it stands for **Knowledge Output PIPE**. The same clips you use throughout the day can give your agent the context to keep working.

The desktop app uses Rust and GPUI and supports English, Japanese, Chinese and Korean. History and search work locally without an account or AI setup. [Try writing a meeting invitation](https://kairi.github.io/kopipe/#try) to see how it works.

## Install a release

Choose [your desktop](https://kairi.github.io/kopipe/#install). The [shell installer](install.sh) and [PowerShell installer](install.ps1) fetch the latest release and run `kopipe setup`. Review the installer before running it.

Coming from v1.1.0? Read [before you upgrade](#upgrade-from-v110) first.

**Linux and macOS**

On Linux, the release needs glibc 2.39 or later, as in Ubuntu 24.04. Check `getconf GNU_LIBC_VERSION` first. On an older system, [build from source](#build-from-source). The shell installer checks that a new binary can start before replacing an existing installation.

On Hyprland and Sway, the installer binds free shortcuts and leaves yours alone. To add none, replace the final `bash` below with `bash -s -- --no-bindings` before running the installer or adding the Omarchy plugin.

```sh
curl -fsSL https://raw.githubusercontent.com/Kairi/kopipe/main/install.sh | bash
```

In Bash, run `source <(kopipe completion bash)` to load completions for this session. Press `Tab` after `kopipe export --output Pro` to complete a folder such as `Project Notes/`. Choose a new filename to avoid overwriting an existing file.

**Windows PowerShell**

```powershell
irm https://raw.githubusercontent.com/Kairi/kopipe/main/install.ps1 | iex
```

**Omarchy**

```sh
omarchy plugin add https://github.com/Kairi/kopipe.git --enable
```

If the binary is missing, click the bar widget to install it. Once installed, left-click the widget to open kopipe. The popup opens without an Omarchy title bar. Click the widget again to close it.

| Desktop | Before your first paste |
| --- | --- |
| Linux | Use a Wayland compositor with clipboard data control, such as Hyprland or Sway. Install `wl-clipboard`. Automatic paste depends on the compositor and available input tools. kopipe recognizes installed terminals by their desktop files. |
| Sway | Install `wtype`. kopipe uses `SWAYSOCK` for app filters, exclusions and automatic terminal paste. Run the daemon in your Sway session. `kopipe setup` binds `Super+Ctrl+V` if the key is free. |
| Hyprland | Try `Super+Ctrl+V`. kopipe targets the original window with either the Lua or legacy shortcut dispatcher. If the popup doesn’t open, follow the [binding instructions](https://kairi.github.io/kopipe/manual.html#hotkey). |
| macOS | Assign a shortcut to `~/.local/bin/kopipe toggle` and grant Accessibility access for automatic paste. Captures text and images (PNG, TIFF, JPEG). |
| Windows | Assign a shortcut to `%LOCALAPPDATA%\kopipe\bin\kopipe.exe` with the argument `toggle`. |

Run `kopipe doctor` and `kopipe status`. If your shell cannot find the command on Linux or macOS, use `~/.local/bin/kopipe`. If the service is offline, start `kopipe daemon` in a terminal and leave it running. Use `kopipe resume` if recording is paused. Bind `kopipe toggle` using its full path on desktops without a shortcut.

`kopipe setup` checks recording and creates a launcher in the Linux app menu, macOS ~/Applications or Windows Start menu. Open Kopipe there and use `Shift+Enter` to copy a clip before setting up a hotkey.

On a new computer, setup also opens a four-step tutorial. Choose your language, theme and launch key, then try a search and paste two items in order. It uses practice items, so your history and clipboard stay as they are. Press `Esc` to skip it, or run `kopipe setup --no-ui` to keep it from opening. To see it again, run `kopipe ui --welcome` or choose **Start interactive tutorial** in the Command Palette (<!--key:OpenCommandPalette-->`Ctrl+Shift+P`). Upgrades don’t open it.

A shortcut bound to `kopipe ui --one-shot` lets you paste a saved clip even when the recorder is offline. The popup closes before sending the paste key to a supported destination. Use `Shift+Enter` to copy only. Start the recorder to capture new clips.

## Try two copies

<p align="center">
  <img src="site/assets/home-simple-en.webp" width="640" alt="The simple window with a search field and the newest copies" />
</p>

1. Copy `Friday 8 January, 2:00 pm` and then `meet.example.com/design-review`.
2. In an email draft, open kopipe and type `fri`. Check the time and press `Enter`.
3. Open it again, type `design` and paste the link. If automatic paste is unavailable, check your destination and use its usual paste shortcut. `Shift+Enter` copies only.

You can paste both in one visit, even if you copied other notes in between. Search for `fri` and press `Ctrl+X` on the time. Then press `Ctrl+A`, type `design` and press `Ctrl+X` on the link. Press `Esc` to clear the search and check the numbers. `Enter` pastes both.

Search with `kensaku` for 検索, `zhongwen` for 中文 or `annyeong` for 안녕하세요. If a Japanese input method turns “hello” into `へっぉ`, that can still find “hello”. Use `app:firefox host:laptop after:24h` when the source app or origin machine is available. A local matcher handles these queries.

With an input method on, kopipe changes the list with each key, before you confirm the word. It also finds these spellings.

| Language | Type | To find |
|---|---|---|
| Japanese | `ほぞん` (yomigana), `すまほ` | 保存, スマホ |
| Chinese | `ㄓㄨㄥㄨㄣˊ` (Zhuyin), `剪贴簿` (the other script), `zhg` (first letters) | 中文, 剪貼簿, 中国 |
| Korean | `검ㅅ` (incomplete), `ㄱㅅ` (first consonants) | 검색 |

You can also type the same keys with the input method off. `rjator` finds 검색 and `5j/ jp6` finds 中文.

## What is new in v1.3.0

- Tailscale sync for clipboard history, snippets, bundles and shell history. Set it up from Settings: choose a computer, choose its role and compare a number on both screens. It works offline, and secrets never sync.
- End-to-end encryption for sync, and a relay-only hub that passes on data it cannot read.
- Search by computer with `host:<name>`. Copies from another computer show its name.
- An optional MCP server for other computers in your Tailscale network, without access to the Vault.
- The Vault key is kept in your OS Keyring when one is available.
- Settings that you can search and change with the keyboard, and Emacs keys in editors.
- Faster search in large histories, and room for 10,000 copies by default.

The [changelog](CHANGELOG.md) has the full list, including security fixes.

### Upgrade from v1.2.0

Quit kopipe, including the popup, and install v1.3.0. Your data and settings stay. On a desktop with an OS Keyring, kopipe moves `vault.key` into it, and v1.2.0 cannot read the Vault after that. Back up the key first with a copy of `vault.key`, or later with `kopipe secret export-key`.

## What was new in v1.2.0

- A simple window with a search field and your newest copies. `Tab` or `Space` opens the detailed window, and `kopipe toggle --details` starts there. From the newest copy, `↑` (or clicking **↑ Saved**) brings out Later and Favorites. The selection slides between rows, unless the system asks for reduced motion.
- On Hyprland, hold `Super+Ctrl` and press `V` repeatedly to pick a recent copy. Release the keys to paste it.
- The popup closes when you move to another window, unless you are editing something.
- Search across the whole saved history, including the text inside images and the page titles of copied links.
- A numbered selection of any rows. Paste, delete, pin or move them together.
- Folders for text and image snippets, draggable into other apps.
- Images that you can mark up (`1`–`5` tools for crop, highlight, mosaic, arrow, and text labels, 5 annotation colors, `Ctrl+Z` / `Ctrl+Shift+Z` undo/redo) and drag into another app, also after an edit.
- Private work bundles and reviewed sharing by ID (including notes-only bundles without attached clips).

### Upgrade from v1.1.0

1. Quit kopipe, including the popup. Make a private backup of the [data directory](https://kairi.github.io/kopipe/manual.html#privacy).
2. Install v1.3.0 and start it. It encrypts the values in the Vault, turns older bundles into private drafts and removes what you deleted for good. Older versions cannot read the Vault after that.
3. Back up your Vault key separately from the database (`kopipe secret export-key` or `vault.key` beside `config.toml`). On desktop sessions with OS Keyring support, kopipe automatically migrates `vault.key` into your OS Keyring (`privacy.vault_key_storage = "auto"`). Without the key the Vault cannot be read.

History, pins, snippets, folders and settings stay. <!--key:position.later-->`Ctrl+5`, <!--key:position.timeline-->`Ctrl+6` and <!--key:position.trash-->`Ctrl+7` now open Later, Events and Bin.

### Build from source

Install stable Rust and the [native build dependencies](.github/workflows/ci.yml) for your platform. The installer downloads a release by default. To use a checkout, build and run its executable directly.

```sh
git clone https://github.com/Kairi/kopipe.git
cd kopipe
cargo build --release --locked --bin kopipe
./target/release/kopipe doctor
```

Quit the installed daemon and popup first. Use the same build for the daemon, popup, CLI and MCP server.

Run `./target/release/kopipe daemon` in one terminal, then `./target/release/kopipe status` and `./target/release/kopipe toggle` in another. On Windows use `.\target\release\kopipe.exe`. Bind the absolute path followed by `toggle` to open it while typing in another app.

On Hyprland and Sway, `kopipe setup` checks for conflicting shortcuts, uses the executable path and verifies registration in an active session. Use `--no-bindings` to manage your own shortcuts. If a watcher stops, `kopipe status` reports `RECORDING FAILED` and `kopipe doctor` explains the next step. The popup also indicates the problem. In `status --json`, `running` describes the daemon and `recorder_error` appears only on failure.

### Keyboard shortcuts

kopipe opens the simple window, which shows a search field and your newest copies. Press `Tab` (even while typing a search) or `Space` for the detailed window with tabs, previews and buttons. Press `Space` again to go back. While you type a search, `Space` adds a space to it; press `Tab`, or `↓` then `Space`, to switch. A tab shortcut opens the detailed window at that tab.

When History is empty, choose **Try a sample** to open an editable meeting reminder. Esc closes the untouched draft. Press `Ctrl+Enter` to save it in Later and `Shift+Enter` to copy. Each history row keeps the last-used time at the right. On larger windows, <!--key:ToggleExpandPreview-->`Ctrl+L` expands the preview to show usage, size, MIME type and hash prefix.

The detailed window shows all enabled tabs, with seven columns by default. Use the column number or press `Alt` with the first letter of the English tab name. For example, <!--key:position.later-->`Ctrl+5` opens Later, <!--key:position.shell-->`Ctrl+Shift+5` opens Commands and <!--key:tab.later-->`Alt+L` opens Later in every language.

| Column | Top row · `Ctrl` + number | Bottom row · `Ctrl+Shift` + number |
| --- | --- | --- |
| 1 | History · `Alt+H` | Text · `Alt+T` |
| 2 | Favorites · `Alt+F` | Images · `Alt+I` |
| 3 | Snippets · `Alt+S` | URLs · `Alt+U` |
| 4 | AI · `Alt+A` | Recent Files · `Alt+R` |
| 5 | Later · `Alt+L` | Commands · `Alt+C` |
| 6 | Events · `Alt+E` | Palette · `Alt+P` |
| 7 | Bin · `Alt+B` | Keyring · `Alt+K` |

Type normally to search. Switch tabs to keep the same query. Numbers follow [your tab order](docs/configuration.md#tab-order-and-shortcuts), while letters stay with each tab. **AI** collects prompts and responses. **Events** combines clips and shell commands by time. **Palette** shows colors and **Keyring** opens the Secret Vault.

If the popup would cross a screen edge at every corner of the caret or pointer, kopipe centers it and fits it to the available area. Its layout and arrow keys always stay top-to-bottom regardless of screen edge placement.

With an empty search, history shows the last used clip first. Find pinned clips in **Favorites**. To keep them at the top of the list, turn on **Show pinned clips first** in **Tabs & Layout** or set `ui.pins_first = true` in the [configuration](docs/configuration.md). This leaves search ranking unchanged.

Hold `Ctrl` for 850 ms to see shortcuts for the current tab and selection (and press any `Ctrl` shortcut directly without releasing). Try it in URLs, then in Recent Files. The guide also follows the focused field, editor, reader, settings, folder prompt and bundle review. Release `Ctrl` to close it. To keep the guide open, click the keyboard icon in the toolbar or footer and press `Esc` when done. In the simple window, the footer also exposes <!--key:EditSelected-->`Ctrl+E` (Edit) directly for editable rows.

| Action | Keys |
| --- | --- |
| Replace a history or bundle search | <!--key:SelectQuery-->`Ctrl+A` selects the current query. Type the new one. |
| Return to the list after a search misses | Choose **Clear search** or press `Esc`. In Snippets, use <!--key:NewSnippet.2-->`Ctrl+Shift+A` to create one even while searching. |
| Move, paste, copy only, go back | <!--key:SelectPrev.2-->`↑` / <!--key:SelectNext.2-->`↓`, <!--key:PasteSelected-->`Enter`, <!--key:CopyOnlySelected-->`Shift+Enter`, <!--key:Quit-->`Esc` |
| Move 10 rows | <!--key:PageUp-->`PageUp` / <!--key:PageDown-->`PageDown` |
| Switch between the simple and the detailed window | <!--key:NextCategory-->`Tab` from the simple window, or <!--key:ToggleDetail-->`Space` with an empty search or after <!--key:SelectPrev.2-->`↑` / <!--key:SelectNext.2-->`↓` |
| Pick a recent copy and paste it with one hand (Hyprland) | Hold `Super+Ctrl` and press `V` twice or more. Release the keys to paste, or press `Esc` to cancel. `Shift` steps back. |
| Open the detailed window at once (Hyprland and Sway, after `kopipe setup`) | `Super+Ctrl+Shift+V` |
| Change the keys that open kopipe | **Settings → Keybindings** (`Ctrl+,`, then `Ctrl+8`). On Hyprland and Sway, also `kopipe config set shortcuts.toggle "Super+Shift+Space"` and `shortcuts.toggle_details`. On other desktops, Settings shows the steps and the command to copy. |
| Change the keys inside kopipe | **Settings → Keybindings**, or for example `kopipe config set keybindings.edit_selected "Ctrl+G"`. [All 12 names](docs/configuration.md#keys-inside-kopipe) |
| Select rows, also from different searches | <!--key:SelectRow-->`Ctrl+X` selects a row and moves to the next one. Press it on a selected row to remove that row. `Ctrl+click`, `Shift+click` and <!--key:ExtendSelectPrev-->`Shift+↑` / <!--key:ExtendSelectNext-->`Shift+↓` also select. `Esc` clears the search first and then the selection. |
| Paste the selection in numbered order | `Enter` pastes [text, images and files one after another](https://kairi.github.io/kopipe/functions.html#paste-in-order). `Shift+Enter` copies a selection of only texts or only files. For 2+ text clips, click the join-mode chip in the selection bar to switch between newline, comma, space, Markdown bullets and a code block. |
| Act on the whole selection | The bar below the list shows the keys. <!--key:DeleteSelected-->`Ctrl+D` deletes, <!--key:TogglePin-->`Ctrl+S` pins, <!--key:OpenSelectedUrl-->`Ctrl+O` opens links, <!--key:SaveToFile-->`Ctrl+Shift+S` saves each row to a file, <!--key:CreateBundle-->`Ctrl+B` starts a private bundle and <!--key:MoveToFolder-->`Ctrl+M` moves snippets to a folder. |
| Switch tabs or fields | <!--key:NextCategory-->`Tab` or <!--key:PrevCategory-->`Shift+Tab`. Use arrows for a snippet choice. |
| Paste a numbered row directly | <!--key:QuickPaste1-->`Alt+1` through <!--key:QuickPaste9-->`Alt+9` when nothing is selected |
| Open a selected URL in the browser | <!--key:OpenSelectedUrl-->`Ctrl+O` |
| Look up the page behind a URL now | <!--key:PreviewLink-->`Ctrl+I`. kopipe [looks up new links by itself](#find-images-and-links). Use this key for a link that it left alone. |
| Drag an image into another app | Drag a row, the preview or **Drag to an app** in the image editor (Wayland and macOS). On Windows and X11, save the image to a file with <!--key:SaveToFile-->`Ctrl+Shift+S`. |
| Switch snippet folders, move snippets | `←` / `→` with an empty search, <!--key:MoveToFolder-->`Ctrl+M` |
| Paste a file URI or copy its path in Recent Files | `Enter` or `Shift+Enter` |
| Find a command, transform, tab or **Sync now** by name | <!--key:OpenCommandPalette-->`Ctrl+Shift+P` or <!--key:OpenCommandPalette.2-->`Ctrl+Space` (includes quick text transforms such as Clean URL, Pretty/Minify JSON, URL/Base64 encode & decode, Trim/Dedent, Quote lines, plus **Paste Rich** / **Paste Markdown** for HTML clips) |
| Pin a clip, move it to Bin, undo | <!--key:TogglePin-->`Ctrl+S`, <!--key:DeleteSelected-->`Ctrl+D`, <!--key:UndoDelete-->`Ctrl+Z` |
| Paste from Bin or restore without pasting | `Enter` or `Ctrl+Enter` |
| Delete permanently in Bin, Snippets or Keyring | <!--key:DeleteSelected-->`Ctrl+D` to review, <!--key:ConfirmPurge-->`Ctrl+Shift+D` to confirm, `Esc` to cancel |
| Read a long clip at the first matching line | <!--key:OpenReaderView-->`Ctrl+R`, then `n` / `N` for the next / previous match. `/` searches inside the reader. `Esc` returns to the history search. |
| Edit, toggle compact view | <!--key:EditSelected-->`Ctrl+E`, <!--key:ToggleCompactMode-->`Ctrl+/` |
| Write a note for later | In History, <!--key:NewSnippet.2-->`Ctrl+Shift+A`, then `Ctrl+S` or `Ctrl+Enter` to save. In Snippets, AI and Keyring, the same keys create an item in that tab. |
| Open Later | <!--key:tab.later-->`Alt+L` or <!--key:jump.later-->`Ctrl+Shift+L`, or run `kopipe ui --tab later` |
| Insert text into a reply or snippet body | <!--key:InsertFromHistory-->`Ctrl+Shift+I`, search, move with <!--key:SelectNext-->`Ctrl+N` / <!--key:SelectPrev-->`Ctrl+P`, then `Enter` or click. `Esc` cancels. |
| Edit an existing text item | <!--key:EditSelected-->`Ctrl+E`, then <!--key:SaveOnly-->`Ctrl+Alt+S` to save in place or `Ctrl+S` to save and paste (save and copy in copy-only mode) |
| Edit with Emacs keys in text editors | Movement: `Ctrl+A` / `Ctrl+E` (line start / end), `Ctrl+F` / `Ctrl+B` / `Ctrl+N` / `Ctrl+P`, `Alt+F` / `Alt+B`, `Alt+<` / `Alt+>`. Editing: `Ctrl+D` / `Ctrl+H`, `Ctrl+K` / `Ctrl+U` / `Ctrl+W` / `Alt+Backspace` / `Alt+D` (in-memory kill buffer), `Ctrl+Y` (yank, or OS paste when empty), `Ctrl+/` or `Ctrl+_` (undo), `Ctrl+Shift+Z` (redo). Search bars keep their normal shortcuts. |
| Open a clip or note in an external editor | <!--key:OpenExternalEditor-->`Ctrl+Shift+E`. File saves update the same item while the editor stays open. |
| Open settings | <!--key:OpenSettings-->`Ctrl+,` (`/` searches all 8 sections, `Ctrl+1`–`Ctrl+8` switch sections, `←` / `→` steps options or reorders tabs, `Ctrl+S` saves and live-reloads daemon workers) |

In Snippets, save `Hello {{name}}, see you on {{day|Tuesday|Friday}} ({{date:+1d:%Y-%m-%d %a}}).` with an optional keyword (such as `meet`) and press `Enter` on the newly selected template. Type a name, press `Tab`, choose Friday with `→` and press `Enter`. Built-in variables also include `{{uuid}}`, `{{date:+1d}}`, `{{date:-7d}}`, `{{date:+2w}}`, `%a`/`%A` weekdays, `{{time}}`, `{{datetime}}`, `{{clipboard}}` and `{{hostname}}`. Type `;meet` in Snippets to filter by keyword, or press <!--key:EditSelected-->`Ctrl+E` to edit a saved snippet in place. More [examples](https://kairi.github.io/kopipe/examples.html) cover the shell, OCR, screenshots, colors and themes.

Code, JSON, SQL, stack traces and unified diffs are classified automatically as `code` (`kind:code`). When you enable **Rich Text Formatting** (`features.rich_text = true`), kopipe keeps `text/html` alongside plain text so you can paste plain text with `Enter`, or choose **Paste Rich** or **Paste Markdown** from the preview or Command Palette.

The folders are above the list of snippets. <!--key:MoveToFolder-->`Ctrl+M` moves the selected snippets to a folder. Type a new name to create one. If you delete a folder, its snippets stay. `Ctrl+Z` brings the folder back.

### Find images and links

If [Tesseract](https://tesseract-ocr.github.io/tessdoc/Installation.html) is installed, the daemon reads the text in each saved image, and a search finds it. Run `kopipe doctor` to see the installed languages and the command that adds a missing one. With Chinese as the display language, install `chi_sim` and `chi_tra` to read simplified and traditional text.

The daemon also looks up the page title, description and picture of each link that you copy. You can then search for the title instead of the address. See [which links it opens](#where-your-data-goes) and how to turn this off.

### Write a reply from earlier clips

Press <!--key:NewSnippet.2-->`Ctrl+Shift+A` in History and start a message. Press <!--key:InsertFromHistory-->`Ctrl+Shift+I`, find a meeting link and press `Enter`. This inserts the full result at the cursor or replaces your selection. The search includes older clips and saved notes. Press `Ctrl+S` to save the message to Later. Your clipboard stays unchanged. Press `Alt+L` to find it again.

To dictate with Superwhisper, put the cursor in the message body before recording. On Hyprland with Lua window rules, kopipe opens a focused floating window so Superwhisper can target kopipe. The original app remains the destination when you press `Enter` on a saved note. Linux and Windows accept `Ctrl+V`, `Ctrl+Shift+V` and `Shift+Insert` in the editor. On macOS use `⌘V`.

To edit outside kopipe, set `$VISUAL` or `$EDITOR` to a command that waits, such as `code --wait` or `emacsclient -t -a ''`. [Recovery instructions](https://kairi.github.io/kopipe/manual.html#external-editor) cover conflicts and failed saves.

An **Unsaved** indicator follows edits. When pasting unsaved changes to an existing text clip or image, press `Ctrl+Enter` again to confirm a one-time paste. At a discard prompt, `Esc` keeps editing and <!--key:ConfirmDiscard-->`Ctrl+Shift+D` discards.

### Save work for later

1. Select a log and press <!--key:CreateBundle-->`Ctrl+B`. Enter a task name, what you tried and the next step.
2. Use `Ctrl+Shift+I` to find more material. Suggestions explain a shared path, source or time. Only items you choose enter the draft.
3. In the item list, use `Alt+↑` / `Alt+↓` to reorder and `Delete` to remove a row. Original clips stay in history.
4. Save privately with `Ctrl+S`. After a restart, press `Ctrl+Shift+B` and find the bundle by name, notes or text. Move through matches with `Ctrl+N` and `Ctrl+P`.

### Share only the version you reviewed

Press `Ctrl+Enter` in the draft (even for a notes-only bundle without attached clips). Check the notes and any ordered items, use `I` to inspect images, or press `Esc` to go back without sharing. Confirm with `Ctrl+Shift+Enter`. The shared version gets its own ID.

- `Enter` or `Ctrl+Shift+C` copies a request for an MCP client. `Ctrl+C` copies a CLI command. `Ctrl+M` copies the reviewed bundle as Markdown (for web chats, issues or docs, without adding it to history).
- `kopipe bundle get <SHARE_ID> --json`, `kopipe bundle export <SHARE_ID> [--out <PATH>]` or `clipboard_get_bundle` with `{"id":"<SHARE_ID>"}` reads or exports that version in one call. Missing or revoked IDs fail. Use `kopipe bundle list` and `kopipe bundle revoke <ID>` from the terminal.
- Private edits leave the shared version unchanged. Sharing again replaces the ID. Open the shared version with `Ctrl+G`, press `Ctrl+R` and confirm with `Ctrl+Shift+Enter` to revoke. Recipients keep anything they already read or exported.

For an assistant that needs only reviewed shares, preview the configuration and register just the client you use.

```sh
kopipe mcp --bundle-only print-config
kopipe mcp --bundle-only install --target codex
```

This connection offers one tool and no prompts. `--read-only` also exposes history, secret requests and text snippets as MCP prompts (`mcp.expose_prompts`, `mcp.prompt_folders`). To capture prompts and responses into the **AI** tab, run `kopipe hook install --target claude|antigravity|codex|cursor|all`. A shell, file access or another MCP connection can give the assistant broader access. See the [MCP guide](docs/mcp.md) and [CLI skill](skills/kopipe/SKILL.md).

### Sync across Tailscale machines & expose MCP in your tailnet

Every computer needs v1.3.0 or later.

Choose one computer in your Tailscale network as the hub. Clients save changes to SQLite first, then exchange them with the hub when online. [Compare the two hub modes](https://kairi.github.io/kopipe/#tailscale-sync).

**Sync v2** encrypts events and images end to end with separate AES-256-GCM keys derived from a shared 32-byte Sync Key using HKDF-SHA256. By default, kopipe prefers the OS keyring and falls back to a separate `sync.key` file (`0600` on Unix). It keeps the key out of `config.toml`. The Sync Key does not encrypt ordinary local history at rest. Legacy plaintext v1 sync requests receive HTTP `426 Upgrade Required`. **Secret Vault entries never sync.**

Start with one of these setups. Replace `omarchy` with the hub's Tailscale hostname and keep `kopipe daemon` running on the hub.

Start sync from the settings window:

1. Run `kopipe daemon` on both computers and connect both to the same Tailscale network.
2. Open Settings → **Sync** (`Ctrl+,`, then `Ctrl+7`) on both.
3. On one, choose the other computer, then choose which one is the hub. **Relay only** passes on encrypted data without being able to read it.
4. Compare the six-digit number on both screens. If it is the same, choose **Numbers match** on both.

kopipe then creates the Sync Key, shares it over an encrypted connection and starts syncing. A relay gets no key. Items you already have are shared only if you leave **Also share what is already saved on this computer** on. The same screen shows which computers sync, when each last synced, and what to do if one can't be reached.

A computer answers connection requests on port `7386` only while its **Sync** settings are open, and only from computers in your Tailscale network. The hub listens on port `7384`. Allow both ports if a firewall blocks Tailscale traffic.

#### Set up sync from a terminal

Use these commands on a computer without a screen:

- **Standard hub** — Run `kopipe sync init --hub` on the hub. It creates the Sync Key and can read synced clips.
- **Relay only** — On a machine without a Sync Key, run `kopipe sync init --hub --relay-only`. On the first client, run `kopipe sync key generate` followed by `kopipe sync init --client omarchy`. Keep the key off the relay.

If you set up the hub from the settings window, also pass its `sync.auth_token` with `--token` when you add a client from a terminal.

For each additional client, securely transfer only the `kopipe-sk1:...` line from `kopipe sync key export` on a device that holds the key. Use a pipe or a temporary file only you can read. Keep the key out of shell history and remove any temporary copy after import.

```sh
# Unix shell
kopipe sync init --client omarchy --key-stdin < /path/to/sync-key.txt
kopipe sync key status
kopipe sync peers
kopipe sync status
```

In PowerShell, use `Get-Content -Raw .\sync-key.txt | kopipe sync init --client omarchy --key-stdin`. Setup from a terminal shares the changes this version has already recorded. To also share older items, run `kopipe sync now --backfill` on that client or standard hub.

A relay-only Hub cannot read contents or images. It can see machine names and IDs, item types, times, sizes, which events concern the same clip, snippet or bundle, and which of them were permanently deleted. Permanent deletion also drops the item's encrypted events from the relay, but its encrypted images stay until the relay needs the space or you run `kopipe sync reset-relay`. The relay keeps up to 5 GiB of encrypted images and deletes the oldest ones when full. A computer that has not received a deleted image yet will not get it, but the original stays on the computer that copied it. Change the limit in **Settings → Sync** on the relay or with `sync.max_relay_bytes`.

To replace the Sync Key, run `kopipe sync key generate --force` on one machine and `kopipe sync key import --stdin` on every other machine that holds it. With a relay-only Hub, also run `kopipe sync reset-relay` there. Then run `kopipe sync now --backfill` on each client. Machines with a different key stop syncing with an error and keep their unsent changes.

Other machines receive bundle drafts and published versions separately, so a shared ID keeps showing the version you published. A stopped share, a deleted snippet or bundle, or a permanently deleted clip does not come back from a machine that was offline. Turning off a type under Sync stops this machine from sending or keeping that type, while a Hub still passes on what other machines send. After turning it on again, run `kopipe sync now --backfill` on the machine that has the items.

Synced clips from another machine display a subtle `@hostname` badge in the list and preview, and can be filtered with `host:<name>`. Run **Sync now** from the Sync settings or the Command Palette (`Ctrl+Shift+P`). Sync and Tailscale MCP (`Ctrl+5`) settings live-reload inside `kopipe daemon`. Synced event logs compact automatically according to `sync.max_sync_events` (default `10000`) and `sync.event_retention_days` (default `30`) while protecting unsynced local client events and per-machine sync history. Run `kopipe doctor` or `kopipe sync status` to inspect Vault key storage, Tailscale CLI detection, connection state, Sync v2 E2EE key health, synced peers, sync log health, and remote MCP settings.

To expose kopipe's MCP server inside your tailnet over stateless Streamable HTTP (`POST /mcp`, Secret Vault tools always disabled on remote connections):

```sh
kopipe config set mcp.tailscale_enabled true
kopipe mcp print-config --tailscale
# Or run standalone in the foreground:
kopipe mcp serve
```

## Where your data goes

- The local data folder holds `kopipe.db` and image blobs. By default unpinned history beyond 10,000 items (configurable up to 50,000+ in Settings) or 30 days since last use moves to Bin. Empty it item by item. Saved bundles keep independent copies.
- Later stores plain text in the same database. Clients with history search access can find it. Pasting, automatic history limits and clearing unpinned clips leave these notes in place. Remove a note explicitly to move it to Bin.
- Recognized secrets can go into a separate Vault table. Its values are encrypted with AES-256-GCM. By default (`privacy.vault_key_storage = "auto"`), kopipe stores the Vault key in your OS Keyring (macOS Keychain, Windows Credential Manager, or Linux Secret Service) — automatically verifying and migrating any legacy `vault.key` file — and falls back to a `0600` file on headless Linux. Use `privacy.vault_key_storage = "keyring"` to fail closed when no OS Keyring is available, or `"file"` for file-only storage. If an existing key is in a locked or unavailable OS Keyring, kopipe reports an error instead of creating another key. Back up the key separately from the database with `kopipe secret export-key` (restore with `kopipe secret import-key --stdin`, inspect with `kopipe secret key-status`, migrate with `kopipe secret migrate-key --to keyring|file`). Losing it prevents recovery. Labels, masked previews, content hashes, ordinary history and old backups remain outside this protection. Labels are visible, values are masked in the list and unpinned entries expire after 24 hours by default. Detection can miss secrets.
- An exact copy of an active manual Vault value stays out of ordinary clipboard history. Longer messages containing the value and existing clips are separate. Use the masked form or pipe UTF-8 into `kopipe secret add --label work --stdin`. A literal on a command line can appear in shell history or process listings. Kopipe skips recognized Vault input commands and leaves your shell’s own history untouched.
- Use `kopipe pause` before copying sensitive information. Replace the clipboard with harmless text before `kopipe resume`. Shell history and agent hooks are separate sources.
- kopipe contacts the website of each link that you copy, to read the page title, description and picture. It does not open local addresses, text written by AI tools or links that look like a sign-in, password reset or unsubscribe link. To turn this off, run `kopipe config set features.link_prefetch false`.
- Text recognition runs on your computer. The file that you drag into another app is a temporary copy. kopipe deletes it after a day.
- An assistant may send the contents it reads to its provider.

## Development and testing

Run `cargo test --workspace --locked` for the standard suite, including [headless GPUI tests](crates/kopipe-ui/src/ui_tests.rs). The [CI workflow](.github/workflows/ci.yml) also builds and opens the release binary on Linux, macOS and Windows. Documentation-only changes run the shortcut, site and tooling checks. A new push to a pull request cancels its older run.

For a shorter development loop, install `just` and Python 3.9+ alongside Rust. Run `just` to list the [commands](justfile).

| Command | What it runs |
| --- | --- |
| `just check` / `just watch` | Type-check all targets once or after each batch of saves. Stop the watcher with Ctrl+C. |
| `just settings` / `just test-ui` | Run the settings tests or the full headless UI suite. |
| `just test` | Run the fast workspace suite, including doctests. |
| `just ui` | Open the popup with temporary sample data and a stub clipboard backend. Esc closes it. |
| `just screenshot` | Compare the simple window, detailed window and settings against [reference images](tests/screenshots) on Linux. |
| `just docs` / `just sync` | Check local site links and documented shortcuts. `sync` also updates the tab tables and marked keys from Rust. |
| `just lint` | Run ShellCheck on scripts and generated Bash, then Clippy on all targets with warnings treated as errors. |
| `just verify` | Check docs, lint, development tools and the full workspace suite on the shared `fast` profile. Linux also runs installer and screenshot checks. |

The commands use `sccache` from your PATH when available. Each worktree keeps its own `target` directory and can reuse cached compilations. An existing `RUSTC_WRAPPER` takes precedence. Set it to an empty string to disable the wrapper.

Linting requires Bash, ShellCheck and Clippy. Tests use `curl` against a local server. On Ubuntu, install `xvfb xauth xdotool imagemagick mesa-vulkan-drivers fonts-noto-cjk` for screenshots. Inspect the images and differences under `target/screenshots/` before running `just update-screenshots` for an intentional change.

For new shortcut references, use `<kbd data-key="OpenSettings">Ctrl+,</kbd>` in HTML or `<!--key:OpenSettings-->` immediately before the Markdown code span. Use the Rust action name, append `.2` for the second binding, or use `tab.later` and `position.later` for a tab’s letter and default position. Review the surrounding text after `just sync`.

For repeated builds, run `cargo build --profile fast --locked --bin kopipe`. The `fast` profile caches builds in `target/fast` and keeps incremental compilation and debug assertions. It omits debug symbols. CI uses this profile for tests. The default profiles keep full debug information for workspace crates and show dependency file names and line numbers in backtraces.

For repeated local tests, run `python3 scripts/test-fast.py` with Python 3.9 or later. The [script](scripts/test-fast.py) uses the `fast` profile and runs native test binaries alongside documentation tests. It splits UI tests across up to 12 processes. Each process runs one UI test at a time because the tests share environment variables. Use Cargo directly if your target requires a custom runner.

After a workspace run, `python3 scripts/test-fast.py --lib ui_tests::keybind_help::` reuses the library test binaries to run just the keyboard guide tests. Add `-p kopipe-ui` to build only that package and its dependencies. Cargo can rebuild dependencies when the package selection changes. Name filters still run matching UI tests in parallel. Options such as `-- --list` and `-- --nocapture` go directly to the test harness.

The default and fast profiles optimize GPUI, search dependencies and SQLite while keeping workspace crates incremental.

On Linux, Cargo and the fast runner pass all 580+ tests across 9 crates, including 250 headless GPUI tests in `kopipe-ui`. The [history workflow tests](crates/kopipe-ui/src/ui_tests/history_workflows.rs) cover selecting across searches, rapid input, mixed image and text selections, reader navigation, 500 pinned clips and clearing a snippet search. On an isolated Wayland desktop, selected text and images reached another app in numbered order, without the note between them. Images dragged from the list, the preview, Recent Files and the image editor reached a GTK app.

The [tab tests](crates/kopipe-ui/src/ui_tests/layout.rs) check both rows, custom order, all four languages and search text across switches. On isolated Hyprland and X11 desktops, all 14 numeric shortcuts, 14 letters and the existing `Ctrl+Shift+L` worked with US and Japanese keyboard layouts.

The [input method tests](crates/kopipe-ui/src/ui_tests/composing.rs) check that each search field follows text that is not confirmed yet. On an isolated Wayland desktop, Mozc, Pinyin, Chewing and Hangul in Fcitx 5 changed the list with each key.

Other tests cover the [simple window](crates/kopipe-ui/src/ui_tests/simple_view.rs), [snippet folders](crates/kopipe-ui/src/ui_tests/folders.rs), [dragged images](crates/kopipe-ui/src/ui_tests/drag_out.rs), sample drafts, expanded previews, launcher creation, finding tabs in the command palette, Vault migration, tamper detection and missing keys. The [keyboard guide tests](crates/kopipe-ui/src/ui_tests/keybind_help.rs) cover all 14 tabs, the 850 ms hold, custom tab order, empty results, selections, editors and confirmation screens. Isolated Wayland checks exercised the guide in all four UI languages. The [editor tests](crates/kopipe-ui/src/ui_tests/drafts.rs) cover insert, undo and unsaved changes. Isolated Wayland checks used synthetic clipboard input and a private Emacs server. On Hyprland 0.57.2, synthetic Japanese text sent to the focused editor reached the original GTK app and foot only after an explicit paste. These checks reproduced Superwhisper’s focus checks and key delivery with test text. Live dictation and native desktop behavior on macOS and Windows still need hands-on checks.

Run `cargo run --release -p kopipe-store --example history_bench` to measure capture, retention and search on a temporary database with 1,000, 5,000, 10,000 and 50,000 synthetic entries. It reports the mean insert time per clip, cold-reload time, and the median of five timed reads per query after warmup. The popup measurement covers loading rows from SQLite. It excludes window creation and rendering.

- [Design and crate responsibilities](docs/design.md)
- [Configuration](docs/configuration.md)
- [Goals and acceptance scenarios](docs/goal.md)
- [Changelog](CHANGELOG.md)
- [Release steps](docs/release.md)

## License

[MIT](LICENSE). The [table of Chinese characters](crates/kopipe-core/src/search/simplified.txt) comes from OpenCC under the [Apache License 2.0](crates/kopipe-core/src/search/LICENSE-OpenCC.txt).
