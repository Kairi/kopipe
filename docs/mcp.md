# Agentic MCP Integration (`kopipe mcp`)

`kopipe` ships a built-in stdio **Model Context Protocol (MCP)** server so AI coding agents (Claude Code, Antigravity, Codex, Cursor, etc.) can search your clipboard history (including Romaji → Japanese/Kanji), inspect recent shell commands, manage reusable snippets, and request permissioned access to quarantined secrets.

---

## Quick Setup

Register `kopipe` in your AI coding agents with one command:

```bash
# Register in Claude Code, Antigravity, Cursor, and Codex
kopipe mcp install --target all

# Or register a specific agent
kopipe mcp install --target claude
kopipe mcp install --target antigravity
kopipe mcp install --target cursor
kopipe mcp install --target codex

# Print raw JSON config instead
kopipe mcp print-config
kopipe mcp print-config --read-only
```

---

## Available MCP Tools (11)

### Read & Search Tools (available in all modes)
| Tool | Description |
| --- | --- |
| `clipboard_search` | Search clipboard history (supports Romaji → Kanji, `kind`, `pinned_only`, `source_app`, `limit`) |
| `clipboard_get` | Read full text or base64 PNG image content for a specific item ULID or the latest copy |
| `clipboard_stats` | Atuin-style clipboard usage statistics (total items, pinned count, top apps) |
| `snippet_list` | Search saved reusable snippets (supports Romaji queries) |
| `shell_history_search` | Search recent shell commands (`bash`, `zsh`, `fish`) to inspect or promote into snippets |
| `secret_list` | List quarantined secrets with **masked previews and metadata only** (never returns raw values) |
| `secret_get` | Request **permissioned** access to a specific secret by ULID (triggers approval/policy check + audit log) |

### Write Tools (disabled with `--read-only` or `mcp.default_read_only = true`)
| Tool | Description |
| --- | --- |
| `clipboard_write` | Write text to the live system clipboard and optionally record it in history |
| `clipboard_pin` | Toggle pin state of a clipboard history item |
| `snippet_save` | Create or update a reusable snippet template (`{{date}}`, `{{clipboard}}`, `{{var:default}}`, `{{env\|a\|b}}`) |
| `snippet_delete` | Delete a saved snippet by ULID |

---

## Secret Vault & Hybrid Permission Model

When `privacy.secret_detection = true` (default), `kopipe` automatically quarantines copied API keys (`sk-`, `ghp_`, `AKIA`, `AIza`, `xoxb-`, JWTs, PEM keys, `export *_API_KEY=...`, etc.) into an isolated `secrets` table (`0600`) separate from normal clipboard history:

- Normal tabs (`All`, `Text`, etc.) and `clipboard_search` **never** expose quarantined secrets.
- The dedicated **`Secrets`** tab displays masked previews (`sk-proj-••••••9a2f`).
- When an AI agent calls `secret_get`:
  1. **`ask` (default)**: `kopipe` displays an interactive approval banner in the GPUI overlay showing the requester, secret label, masked preview, and reason, with **Allow Once**, **Allow Session**, and **Deny** buttons (30s timeout defaults to Deny).
  2. **`allow_session` / `secret_allow_rules`**: Auto-approves matching requesters/labels according to your `config.toml`.
  3. **`deny`**: Rejects all MCP secret access requests.
- Every attempt (approved, denied, or timed out) is recorded in the audit log:

```bash
kopipe secret list
kopipe secret audit -n 20
```
