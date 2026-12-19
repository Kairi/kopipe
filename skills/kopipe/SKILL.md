---
name: kopipe
description: Use the kopipe CLI (or MCP server) to search clipboard history with CJK romanized queries (Japanese Romaji, Chinese Pinyin, Korean Romaja), inspect recent shell commands, manage reusable snippets, and run commands with permissioned zero-knowledge secrets (`kopipe secret exec`). Use when the user references something they copied, asks to save snippets, inspect clipboard/shell history, or use a copied API key/token safely.
---

# kopipe — Human-first, Agentic Clipboard Manager Skill

Prefer the `kopipe` CLI with `--json` when you have shell access (zero token overhead, works across all agents). Fall back to `kopipe` MCP tools when running in a shell-less client (e.g. Claude Desktop), when reading clipboard images natively, or when the shell sandbox blocks Unix sockets.

## Core Commands (always pass `--json` for structured output)

### Clipboard History
```bash
# Search history (supports English, Japanese Romaji, Chinese Pinyin, Korean Romaja)
kopipe search "kensaku" --json -n 20
kopipe search "zhongwen" --json
kopipe search "hangugeo" --json
kopipe search --pinned --json

# Read full text (or blob path for images) of the latest or a specific item
kopipe get --json
kopipe get <ULID> --json

# Copy text to the live clipboard (and record in history unless --no-record)
kopipe write "text to copy" --json

# Toggle pin on a history item
kopipe pin <ULID> --json

# History stats & daemon status
kopipe status --json
kopipe stats --json
```

### Shell History & Snippets
```bash
# Search recent bash / zsh / fish commands
kopipe shell-history "docker" --json -n 30

# List or search snippets (supports CJK romanized queries)
kopipe snippet list "deploy" --json

# Save a reusable snippet template ({{date}}, {{clipboard}}, {{var:default}}, {{env|dev|stg|prod}})
kopipe snippet add --folder Shell --title "Deploy" --keyword dep --body "deploy --env {{env|dev|stg|prod}}" --json

# Delete a snippet
kopipe snippet delete <ULID> --json
```

### Quarantined Secrets (Zero-Knowledge Preferred!)
API keys, tokens, JWTs, and PEM private keys are stored separately from normal clipboard history.

```bash
# 1. List quarantined secrets (masked previews & metadata ONLY — never raw values)
kopipe secret list --json

# 2. PREFERRED (Zero-Knowledge): Inject approved secret(s) directly into a child process env
#    without printing plaintext into your context. Triggers interactive user approval.
kopipe secret exec \
  --env OPENAI_API_KEY=<SECRET_ULID> \
  --requester "coding-agent" \
  --reason "Run integration test suite" \
  -- pytest tests/integration

# 3. Only if raw value is strictly required: request permissioned access (triggers approval + audit log)
kopipe secret get <SECRET_ULID> --requester "coding-agent" --reason "Configure local .env" --json

# View secret access audit log
kopipe secret audit -n 20 --json
```

### Configuration & Diagnostics
```bash
kopipe config show --json
kopipe config get ui.tabs --json
kopipe config set features.auto_paste false
kopipe doctor
```
