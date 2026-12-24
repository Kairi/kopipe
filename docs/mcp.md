# Connect an assistant to kopipe

You can use clipboard history, snippets and private bundles without an AI client. For a handoff, choose how much access the client needs.

| Server command | Tools | Access |
| --- | ---: | --- |
| `kopipe mcp --bundle-only` | 1 | Retrieve a reviewed share by ID |
| `kopipe mcp --read-only` | 8 | Also read history, shell commands, snippets and masked secret metadata, and request secret values |
| `kopipe mcp` | 13 by default | Also write clipboard text, pin clips, edit snippets and create private text bundles |

These modes apply to a single stdio MCP connection. The server cannot limit other processes, shell access, other connections or an assistant that can read local files. Check the permissions of the client you use. An assistant can send information it reads to its provider.

## Share one reviewed task

Use the [source preview](../README.md#build-the-source-preview) for the popup, daemon, CLI and MCP client. On v1.1.0, `Ctrl+B` immediately copies the combined text and exposes the latest bundle to connected tools without a review. That release has no bundle-only mode.

1. Check that `kopipe bundle get --help` requires `<SHARE_ID>`.
2. Preview the configuration with `kopipe mcp --bundle-only print-config`. To update Codex, run `kopipe mcp --bundle-only install --target codex`. Other targets are `claude`, `antigravity` and `cursor`. Specify one target unless you intend to configure all supported clients.
3. Restart the client and verify that the kopipe connection lists only `clipboard_get_bundle`. If you edit the configuration manually, point it at the same executable and pass `["mcp", "--bundle-only"]` as arguments.
4. Select a log in kopipe, press `Ctrl+B` and name the task. Use `Ctrl+K` to find related material. Add the items you need, in the order you want. Fill in what you tried and the next step. `Ctrl+S` saves a private draft.
5. Reopen it with `Ctrl+Shift+B`. Press `Ctrl+Enter` and inspect the name, notes and every entry. Press `I` to inspect images. `Esc` backs out of review without sharing. Remove sensitive information even if the detector didn’t flag it.
6. Press `Ctrl+Shift+Enter` to share the reviewed version. `Ctrl+Shift+C` copies the MCP request. Paste it into a client you trust. For a terminal, `Ctrl+C` copies the equivalent CLI command.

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
```

The JSON has `id`, `name`, `tried`, `next` and `entries`. Text entries include `kind` and `text`. By default an image has `kind`, `mime_type` and base64 `data`. With `--out`, the CLI writes PNG files into a new directory when images are present and returns `path` instead of `data`. Use a destination that doesn’t exist. The configured `mcp.max_image_bytes` limit applies to both paths.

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

The Vault is a separate table in the local SQLite database. The source preview encrypts values with a local key file beside config.toml. v1.1.0 stores them in plain text. Labels are visible. Recognized tokens can be routed there during capture. Detection can miss secrets in text or images. Check material before sharing. Unpinned entries expire after 24 hours by default.

With `mcp.secret_access_policy = "ask"`, a request without an applicable grant or allow rule needs approval. Check the requester, secret label, reason and requested scope. A missing approval UI or timeout does not grant access. Use `"deny"` to reject requests. The `"allow_session"` policy grants requests automatically. Allow rules can match substrings of requester, label or detector. Requester text is supplied by the caller, so it does not establish identity.

`kopipe secret list --json` shows masked entries. `kopipe secret audit -n 20` shows recorded decisions. An approved `secret_get` returns the raw value. `kopipe secret exec` can instead pass an approved value through a child process environment. The child can still read, print or transmit the value. The approval prompt shows the full command, so keep secrets out of its arguments.
