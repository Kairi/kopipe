# Connect an assistant to kopipe

You can use clipboard history, snippets and private bundles without an AI client. For a handoff, choose how much access the client needs.

| Server command | Tools | Prompts | Access |
| --- | ---: | --- | --- |
| `kopipe mcp --bundle-only` | 1 | None | Retrieve a reviewed share by ID |
| `kopipe mcp --read-only` | 8 | Text snippets* | Also read history, shell commands, snippets and masked secret metadata, and request secret values |
| `kopipe mcp` | 13 by default | Text snippets* | Also write clipboard text, pin clips, edit snippets and create private text bundles |

\* Controlled by `mcp.expose_prompts` (default `true`) and `mcp.prompt_folders` (default `[]` = all folders). Snippets that look like secrets are skipped, and `{{clipboard}}` expands to blank. `--bundle-only` never advertises or serves MCP prompts.

These modes apply to a single stdio MCP connection. The server cannot limit other processes, shell access, other connections or an assistant that can read local files. Check the permissions of the client you use. An assistant can send information it reads to its provider.

## Share one reviewed task

Use v1.2.0 or later for the popup, daemon, CLI and MCP client. Earlier versions share a bundle without a review and have no bundle-only mode.

1. Check that `kopipe bundle get --help` requires `<SHARE_ID>`.
2. Preview the configuration with `kopipe mcp --bundle-only print-config`. To update Codex, run `kopipe mcp --bundle-only install --target codex`. Other targets are `claude`, `antigravity` and `cursor`. Specify one target unless you intend to configure all supported clients.
3. Restart the client and verify that the kopipe connection lists only `clipboard_get_bundle`. If you edit the configuration manually, point it at the same executable and pass `["mcp", "--bundle-only"]` as arguments.
4. Select a log in kopipe, press `Ctrl+B` and name the task. Use `Ctrl+Shift+I` to find related material. Add the items you need, in the order you want. Fill in what you tried and the next step. `Ctrl+S` saves a private draft.
5. Reopen it with `Ctrl+Shift+B`. Press `Ctrl+Enter` and inspect the name, notes and every entry. Press `I` to inspect images. `Esc` backs out of review without sharing. Remove sensitive information even if the detector didn’t flag it.
6. Press `Ctrl+Shift+Enter` to share the reviewed version. `Ctrl+Shift+C` copies the MCP request, `Ctrl+C` copies the equivalent CLI command, and `Ctrl+M` copies the reviewed bundle as Markdown (for web chats, issues or docs, without recording it in history). Paste into a client you trust.

A private bundle ID cannot retrieve a share. The IDs identify different objects. Private edits leave the reviewed version in place. Sharing again issues a new ID and invalidates the old one. Open the shared version with `Ctrl+G`, use `Ctrl+R` and confirm with `Ctrl+Shift+Enter` to stop further reads. Saved bundles have their own copies of the original clips. Deleting a clip from Trash does not remove it from saved bundles.

## Retrieve by ID

For MCP call `clipboard_get_bundle` with exactly one required parameter.

```json
{"id":"<SHARE_ID>"}
```

The first text block contains JSON with `id`, `name`, `tried`, `next` and `entry_kinds`. The remaining blocks are the ordered text or PNG image entries. The server returns an error for an absent, malformed, unknown or revoked share ID. There is no “latest” fallback.

For the CLI, replace the placeholder with the share ID.

```sh
kopipe bundle get <SHARE_ID> --json
kopipe bundle get <SHARE_ID> --json --out ./review-images
kopipe bundle export <SHARE_ID> --out ./review.md
kopipe bundle list --json
kopipe bundle revoke <BUNDLE_OR_SHARE_ID>
```

The JSON has `id`, `name`, `tried`, `next` and `entries`. Text entries include `kind` and `text`. By default an image has `kind`, `mime_type` and base64 `data`. With `--out`, `kopipe bundle get` writes PNG files into a new directory when images are present and returns `path` instead of `data`. `kopipe bundle export` writes the reviewed bundle as Markdown to stdout or to a new file/directory (saving images in a new `images/` directory beside the file when present). Use a destination that doesn’t exist. The configured `mcp.max_image_bytes` limit applies to both paths.

Keep the ID private. A holder with access to the same local store can read the share. Revocation cannot recall messages, assistant context, downloaded images or exported files.

## Other tools

Use these broader connections only when you intend to make the corresponding data available.

| Additional read tool | What it exposes |
| --- | --- |
| `clipboard_search` | Saved history matching a query or filters |
| `clipboard_get` | The latest clip or a clip by ID, including image content |
| `clipboard_stats` | Counts and source apps |
| `snippet_list` | Saved snippet templates |
| `shell_history_search` | Available command history |
| `secret_list` | Visible labels, masked previews and metadata |
| `secret_get` | A secret value if policy permits |

Full mode adds `clipboard_write`, `clipboard_pin`, `snippet_save`, `snippet_delete` and `clipboard_create_bundle`. The last one takes supplied `text` and an optional `name` and saves a private draft. It cannot publish that draft or add arbitrary history IDs. Set `mcp.default_read_only = true` to disable write tools by default. Installing over a restricted kopipe entry preserves its restrictions. Review the final client configuration for duplicate connections.

## Vault and approval

The Vault is a separate table in the local SQLite database. Its values are encrypted with AES-256-GCM using a key stored in your OS Keyring (`privacy.vault_key_storage = "auto"`, with automatic migration from legacy `vault.key` and `0600` file fallback on headless systems). Labels are visible. Recognized tokens can be routed there during capture. Detection can miss secrets in text or images. Check material before sharing. Unpinned entries expire after 24 hours by default.

With `mcp.secret_access_policy = "ask"`, a request without an applicable grant or allow rule needs approval. Check the requester, secret label, reason and requested scope. A missing approval UI or timeout does not grant access. Use `"deny"` to reject requests. The `"allow_session"` policy grants requests automatically. Allow rules match parts of a secret's label or detector. They never match the requester, because the caller supplies that text and it does not establish identity.

`kopipe secret list --json` shows masked entries. `kopipe secret audit -n 20` shows recorded decisions. An approved `secret_get` returns the raw value. `kopipe secret exec` can instead pass an approved value through a child process environment. The child can still read, print or transmit the value. The approval prompt shows the full command, so keep secrets out of its arguments.

## Expose MCP over Tailscale (Streamable HTTP)

You can expose kopipe's MCP server to other machines in your Tailscale tailnet over stateless Streamable HTTP (`POST /mcp`). By default kopipe binds exclusively to your local Tailscale IP (`100.x.y.z`), and **`secret_list` and `secret_get` are unconditionally disabled** on remote HTTP connections.

```sh
# Enable inside `kopipe daemon`
kopipe config set mcp.tailscale_enabled true
# Optional: require a Bearer token
kopipe config set mcp.tailscale_auth_token "replace-with-random-token"
# Optional: restrict remote tools to read-only or reviewed bundles only
kopipe config set mcp.tailscale_bundle_only true
# Print client JSON snippet pointing to your Tailscale MagicDNS name or IP
kopipe mcp print-config --tailscale

# Or run standalone in the foreground
kopipe mcp serve --port 7385
```

### HTTP endpoints and client compatibility

- `POST /mcp` accepts single JSON-RPC 2.0 requests and batches with `Content-Type: application/json` (including `Transfer-Encoding: chunked`). Notifications and notification-only batches return `202 Accepted`. Wrong `Content-Type` returns `415`, malformed JSON or empty batches return `400`, oversized headers return `431`, and oversized bodies return `413`.
- `GET /mcp` returns `405 Method Not Allowed` with `Allow: POST, DELETE` (this server is stateless and does not open SSE streams).
- `DELETE /mcp` returns `204 No Content`.
- `GET /health` returns server status JSON without requiring a JSON-RPC payload.
- When `mcp.tailscale_auth_token` (or `--token`) is set, missing or invalid `Authorization: Bearer <token>` headers return `401 Unauthorized` with `WWW-Authenticate: Bearer`.

### Live reload and diagnostics

You can configure all `mcp.tailscale_*` options from Settings (`Ctrl+,` → **AI & MCP**, `Ctrl+5`), `kopipe config set`, or `config.toml`. `kopipe daemon` stops, starts, or restarts the HTTP listener live when these settings change.

When Tailscale is offline, `kopipe daemon` continues operating locally without error and retries binding once Tailscale comes back online. Run `kopipe doctor` to check Tailscale CLI availability, tailnet status, and remote MCP configuration warnings (such as an empty token on a remote bind).
