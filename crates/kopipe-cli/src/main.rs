mod bundle;
mod daemon;
mod hooks;
mod mcp;
mod setup;

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ColorFormat, ColorPickerBackend, ContentKind, HistoryQuery,
    KopipeConfig, NewHistoryEntry, WindowContext, WindowContextBackend, classify_text,
};
use kopipe_ipc::{
    IpcRequest, IpcResponse, UiCommand, UiResponse, default_socket_path, default_ui_pid_path,
    default_ui_socket_path, send_request, send_request_if_running, send_request_with_timeout,
    send_ui_command,
};
use kopipe_platform::{
    PlatformClipboardBackend, PlatformColorPickerBackend, PlatformWindowBackend,
    record_shell_command, scan_shell_history, shell_init_script, shorten_display_dir,
};
use kopipe_ui::CategoryTab;
use mcp::{LiveMcpBackend, McpBackend as _};
use serde_json::json;
use std::fs;
use std::process::Command;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "kopipe",
    about = "kopipe — The Knowledge & Output Pipe (Human-first, Agentic Rust + GPUI clipboard manager)"
)]
struct Cli {
    /// Output structured JSON to stdout (for scripts and AI coding agents)
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: CommandArg,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliColorFormat {
    Hex,
    Rgb,
    Hsl,
    Oklch,
}

impl From<CliColorFormat> for ColorFormat {
    fn from(v: CliColorFormat) -> Self {
        match v {
            CliColorFormat::Hex => ColorFormat::Hex,
            CliColorFormat::Rgb => ColorFormat::Rgb,
            CliColorFormat::Hsl => ColorFormat::Hsl,
            CliColorFormat::Oklch => ColorFormat::Oklch,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliInitialTab {
    All,
    Pinned,
    Snippets,
    Prompts,
    Text,
    Images,
    Links,
    Files,
    Shell,
    Colors,
    Secrets,
    Trash,
}

impl From<CliInitialTab> for CategoryTab {
    fn from(v: CliInitialTab) -> Self {
        match v {
            CliInitialTab::All => CategoryTab::All,
            CliInitialTab::Pinned => CategoryTab::Pinned,
            CliInitialTab::Snippets => CategoryTab::Snippets,
            CliInitialTab::Prompts => CategoryTab::Prompts,
            CliInitialTab::Text => CategoryTab::Text,
            CliInitialTab::Images => CategoryTab::Images,
            CliInitialTab::Links => CategoryTab::Links,
            CliInitialTab::Files => CategoryTab::Files,
            CliInitialTab::Shell => CategoryTab::Shell,
            CliInitialTab::Colors => CategoryTab::Colors,
            CliInitialTab::Secrets => CategoryTab::Secrets,
            CliInitialTab::Trash => CategoryTab::Trash,
        }
    }
}

#[derive(Debug, Subcommand)]
enum CommandArg {
    /// Launch the GPUI overlay popup (stays resident by default for instant toggle)
    Ui {
        /// Initial category tab to open
        #[arg(long, value_enum, default_value_t = CliInitialTab::All)]
        tab: CliInitialTab,
        /// Start the resident UI server in the background without opening a window yet
        #[arg(long)]
        background: bool,
        /// Exit the process when the popup closes instead of staying resident
        #[arg(long)]
        one_shot: bool,
    },
    /// Toggle the GPUI overlay popup (close if open, otherwise open)
    Toggle,
    /// Run the background Wayland clipboard watcher daemon
    Daemon,
    /// Pause clipboard recording (incognito mode)
    Pause,
    /// Resume clipboard recording
    Resume,
    /// Print daemon and history status
    Status,
    /// Pick a color from the screen via hyprpicker, convert format, and save to history
    PickColor {
        /// Output & clipboard format
        #[arg(long, value_enum, default_value_t = CliColorFormat::Hex)]
        format: CliColorFormat,
        /// Reopen the kopipe UI on the Colors tab after picking
        #[arg(long)]
        reopen_ui: bool,
    },
    /// Capture a screen region, extract text via OCR (tesseract), and copy to clipboard
    Ocr {
        /// Optional existing image path to OCR instead of capturing screen
        #[arg(long)]
        file: Option<std::path::PathBuf>,
    },
    /// Search clipboard history from the terminal (supports CJK Romaji / Pinyin / Romaja)
    Search {
        /// Search query (supports English, Japanese Romaji, Chinese Pinyin, Korean Romaja)
        #[arg(default_value = "")]
        query: String,
        /// Show only pinned items
        #[arg(long)]
        pinned: bool,
        /// Maximum items to display
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },
    /// Get full content of a clipboard history item by ULID (or the latest item if omitted)
    Get {
        /// Optional ULID of the clipboard item (defaults to latest)
        id: Option<String>,
    },
    /// Export a clipboard item (text or image) directly to a file
    Export {
        /// Optional ULID or 1-based history index (defaults to latest item)
        id: Option<String>,
        /// Output file path (defaults to ui.export_dir/kopipe-<timestamp>.<ext>)
        #[arg(short = 'o', long)]
        output: Option<std::path::PathBuf>,
    },
    /// Write text to the live system clipboard and optionally record it in history
    Write {
        /// Text to copy to clipboard
        text: String,
        /// Do not record this copy in kopipe history
        #[arg(long)]
        no_record: bool,
        /// Source app label recorded in history
        #[arg(long, default_value = "kopipe-cli")]
        source_app: String,
    },
    /// Toggle pinned state of a clipboard history item by ULID
    Pin {
        /// ULID of the clipboard item
        id: String,
    },
    /// Search recent shell command history (bash, zsh, fish, powershell, atuin)
    ShellHistory {
        /// Optional search query (supports `dir:<path>`, `after:24h`, `before:1d`)
        #[arg(default_value = "")]
        query: String,
        /// Filter by working directory substring
        #[arg(short = 'd', long)]
        dir: Option<String>,
        /// Maximum commands to return
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
    },
    /// Print a lightweight shell hook script that records commands with their working directory (`$PWD`)
    ShellInit {
        /// Target shell (zsh, bash, fish, powershell)
        shell: String,
    },
    /// Record a shell command and working directory into kopipe's local shell history log
    ShellRecord {
        /// Shell name (zsh, bash, fish, powershell)
        #[arg(long, default_value = "shell")]
        shell: String,
        /// Working directory where the command ran
        #[arg(long)]
        cwd: Option<String>,
        /// Command line text
        #[arg(long)]
        cmd: String,
    },
    /// Show Atuin-style clipboard statistics
    Stats,
    /// Move all unpinned history items to Trash
    Clear,
    /// Manage reusable snippets (supports JSON and Clipy XML import)
    Snippet {
        #[command(subcommand)]
        action: SnippetAction,
    },
    /// Read a bundle shared from Kopipe
    Bundle {
        #[command(subcommand)]
        action: BundleAction,
    },
    /// Run or configure a stdio MCP server for AI agents
    Mcp {
        #[command(flatten)]
        options: mcp::McpOptions,
        #[command(subcommand)]
        action: Option<McpAction>,
    },
    /// Manage quarantined secrets (API keys, tokens) and view MCP access audit logs
    Secret {
        #[command(subcommand)]
        action: SecretAction,
    },
    /// Capture AI agent prompts & responses via lifecycle hooks (Claude Code, Antigravity, generic)
    Hook {
        #[command(subcommand)]
        action: HookAction,
    },
    /// View or edit kopipe configuration (~/.config/kopipe/config.toml)
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Initialize config, background service, shell completions, and keybindings
    Setup {
        /// Register MCP for all clients. For shares only, use `kopipe mcp --bundle-only install`.
        #[arg(long)]
        mcp: bool,
        /// Skip installing systemd / LaunchAgent background service
        #[arg(long)]
        no_service: bool,
        /// Skip updating Hyprland keybindings
        #[arg(long)]
        no_bindings: bool,
    },
    /// Diagnose kopipe installation, dependencies, daemon, and MCP registrations
    Doctor,
    /// Generate shell completion scripts (bash, zsh, fish, elvish, powershell)
    #[command(visible_alias = "completions")]
    Completion {
        /// Target shell
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[derive(Debug, Subcommand)]
enum HookAction {
    /// Capture a user prompt submitted to an agent (reads JSON/text from stdin or --text)
    Prompt {
        /// Agent identifier label (e.g. claude, agy, agent)
        #[arg(long, default_value = "agent")]
        agent: String,
        /// Explicit prompt text (if omitted, reads stdin)
        #[arg(long)]
        text: Option<String>,
        /// Also copy prompt to the live OS clipboard (overrides config)
        #[arg(long)]
        copy: bool,
    },
    /// Capture an AI agent's response (records in history and auto-copies to clipboard by default)
    Response {
        /// Agent identifier label (e.g. claude, agy, agent)
        #[arg(long, default_value = "agent")]
        agent: String,
        /// Explicit response text (if omitted, reads stdin)
        #[arg(long)]
        text: Option<String>,
        /// Record in kopipe history only without copying to the live OS clipboard
        #[arg(long)]
        no_copy: bool,
    },
    /// Install kopipe lifecycle hooks into Claude Code and/or Antigravity
    Install {
        /// Target agent (claude, antigravity, all)
        #[arg(long, default_value = "all")]
        target: String,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigAction {
    /// Print the effective configuration as TOML
    Show,
    /// Print the path to config.toml
    Path,
    /// Read a configuration value by dotted key (e.g. ui.tabs, features.auto_paste)
    Get { key: String },
    /// Update a configuration value by dotted key and notify daemon/UI
    Set { key: String, value: String },
    /// Open config.toml in $VISUAL / $EDITOR and reload on exit
    Edit,
    /// Reset config.toml back to default values
    Reset,
    /// Ask running daemon and UI to reload config.toml
    Reload,
}

#[derive(Debug, Subcommand)]
enum BundleAction {
    /// Read a reviewed snapshot by share ID, including its notes and images
    Get {
        /// Share ID displayed after you confirm sharing in Kopipe
        #[arg(value_parser = bundle::parse_share_id)]
        share_id: ulid::Ulid,
        /// Save PNGs in a new directory and return paths instead of base64. Requires --json.
        /// Revoking the share does not delete these copies.
        #[arg(long, value_name = "NEW_DIR")]
        out: Option<std::path::PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum McpAction {
    /// Print ready-to-paste MCP client configuration JSON
    PrintConfig,
    /// Register MCP for clients. Retains existing --bundle-only and --read-only restrictions.
    Install {
        /// Target agent (claude, antigravity, cursor, codex, all)
        #[arg(long, default_value = "all")]
        target: String,
    },
}

#[derive(Debug, Subcommand)]
enum SecretAction {
    /// List quarantined secrets (masked previews only)
    List {
        #[arg(default_value = "")]
        query: String,
    },
    /// Manually store a secret in the isolated vault
    #[command(group(clap::ArgGroup::new("input").required(true).args(["stdin", "value"])))]
    Add {
        #[arg(long)]
        label: String,
        /// Read UTF-8 from a file or pipe, removing one final LF or CRLF
        #[arg(long)]
        stdin: bool,
        /// Literal value visible in process arguments and shell history. Prefer --stdin
        #[arg(long)]
        value: Option<String>,
    },
    /// Delete a secret by ULID
    Delete { id: String },
    /// Request permissioned access to a quarantined secret (triggers approval & audit log)
    Get {
        /// ULID of the secret from `kopipe secret list`
        id: String,
        /// Requester name shown in the approval prompt and audit log
        #[arg(long, default_value = "kopipe-cli")]
        requester: String,
        /// Optional reason shown to the user in the approval prompt
        #[arg(long)]
        reason: Option<String>,
    },
    /// Zero-knowledge execution: inject approved secret(s) as env vars into a command without printing them
    Exec {
        /// Environment mapping(s) in KEY=<secret_ulid> format (repeatable)
        #[arg(long = "env", required = true)]
        envs: Vec<String>,
        /// Requester name shown in the approval prompt and audit log
        #[arg(long, default_value = "kopipe-cli")]
        requester: String,
        /// Optional reason shown to the user in the approval prompt
        #[arg(long)]
        reason: Option<String>,
        /// Command and arguments to execute (after `--`)
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Show recent MCP/CLI secret access audit logs
    Audit {
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Debug, Subcommand)]
enum SnippetAction {
    /// List snippets (optionally filtered by query, supports Romaji)
    List {
        #[arg(default_value = "")]
        query: String,
    },
    /// Add a new snippet
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        body: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        keyword: Option<String>,
    },
    /// Delete a snippet by ULID
    Delete { id: String },
    /// Import snippets from a JSON or Clipy XML file
    Import { path: std::path::PathBuf },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    // Ultra-fast path for `kopipe toggle` and `kopipe completion`:
    // skip tracing_subscriber setup so toggle is instant and completion stdout stays clean.
    match &cli.command {
        CommandArg::Toggle => return toggle_ui(),
        CommandArg::Completion { shell } => {
            generate_completion(*shell, &mut std::io::stdout());
            return Ok(());
        }
        _ => {}
    }

    // MCP uses stdout exclusively for JSON-RPC 2.0 frames, so route logs to stderr.
    let default_filter = "kopipe=info,kopipe_core=info,kopipe_platform_linux=info,kopipe_platform_macos=info,kopipe_platform_windows=info,kopipe_store=info,kopipe_ui=info,gpui=error,gpui_component=error,gpui_renderer_wgpu=error,gpui_platform_linux=error,gpui_platform_windows=error";
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(default_filter)),
        )
        .init();

    let sock = default_socket_path();
    let as_json = cli.json;

    match cli.command {
        CommandArg::Ui {
            tab,
            background,
            one_shot,
        } => {
            let tab: CategoryTab = tab.into();
            if one_shot {
                let hypr = PlatformWindowBackend::new(KopipeConfig::load_or_default());
                let target_window = hypr.active_window().ok().flatten();
                let pid_path = default_ui_pid_path();
                let _ = fs::write(&pid_path, std::process::id().to_string());
                kopipe_ui::run_ui(target_window, tab);
                let _ = fs::remove_file(&pid_path);
            } else if background {
                if send_ui_command(&default_ui_socket_path(), &UiCommand::Ping).is_ok() {
                    return Ok(());
                }
                kopipe_ui::run_ui_server(None, None)?;
            } else {
                let ui_sock = default_ui_socket_path();
                if matches!(
                    send_ui_command(
                        &ui_sock,
                        &UiCommand::Open {
                            tab: tab.as_str().to_string(),
                        },
                    ),
                    Ok(UiResponse::Ok)
                ) {
                    return Ok(());
                }
                let hypr = PlatformWindowBackend::new(KopipeConfig::load_or_default());
                let target_window = hypr.active_window().ok().flatten();
                kopipe_ui::run_ui_server(Some(tab), target_window)?;
            }
        }
        CommandArg::Toggle => {
            toggle_ui()?;
        }
        CommandArg::Daemon => {
            daemon::run_daemon()?;
        }
        CommandArg::PickColor { format, reopen_ui } => {
            handle_pick_color(&sock, format.into(), reopen_ui)?;
        }
        CommandArg::Ocr { file } => {
            handle_ocr(&sock, file, as_json)?;
        }
        CommandArg::Pause => match send_request(&sock, &IpcRequest::Pause) {
            Ok(IpcResponse::Ok) => println!("kopipe: paused (incognito mode)"),
            Ok(other) => anyhow::bail!("kopipe: unexpected response: {other:?}"),
            Err(err) => anyhow::bail!("kopipe daemon not running: {err}"),
        },
        CommandArg::Resume => match send_request(&sock, &IpcRequest::Resume) {
            Ok(IpcResponse::Ok) => println!("kopipe: resumed"),
            Ok(IpcResponse::Error { message }) => anyhow::bail!("kopipe: {message}"),
            Ok(other) => anyhow::bail!("kopipe: unexpected response: {other:?}"),
            Err(err) => anyhow::bail!("kopipe daemon not running: {err}"),
        },
        CommandArg::Status => match send_request(&sock, &IpcRequest::Status) {
            Ok(IpcResponse::Status {
                paused,
                recorder_error,
                history_count,
                pinned_count,
                sync_record_count,
                host_id,
                hostname,
            }) => {
                if as_json {
                    let mut status = json!({
                        "running": true,
                        "paused": paused,
                        "host_id": host_id,
                        "hostname": hostname,
                        "history_count": history_count,
                        "pinned_count": pinned_count,
                        "sync_record_count": sync_record_count,
                    });
                    if let Some(error) = recorder_error {
                        status["recorder_error"] = json!(error);
                    }
                    println!("{}", serde_json::to_string_pretty(&status)?);
                } else {
                    println!(
                        "kopipe daemon: {} | host={} | items={} (pinned={}) | sync_records={}",
                        match (recorder_error, paused) {
                            (Some(_), _) => "RECORDING FAILED",
                            (None, true) => "PAUSED",
                            (None, false) => "RUNNING",
                        },
                        hostname,
                        history_count,
                        pinned_count,
                        sync_record_count
                    );
                    if let Some(error) = recorder_error {
                        println!("{}", setup::recorder_hint(error));
                    }
                }
            }
            Ok(other) => println!("kopipe: unexpected response: {other:?}"),
            Err(_) => {
                let palette = kopipe_platform::load_platform_theme();
                if as_json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "running": false,
                            "socket": sock.display().to_string(),
                            "theme": palette.name,
                        }))?
                    );
                } else {
                    println!(
                        "kopipe daemon: OFFLINE | socket={} | theme={}",
                        sock.display(),
                        palette.name
                    );
                }
            }
        },
        CommandArg::Search {
            query,
            pinned,
            limit,
        } => {
            let hq = HistoryQuery {
                query,
                pinned_only: pinned,
                limit,
                ..Default::default()
            };
            let items = match send_request(&sock, &IpcRequest::Search { query: hq.clone() }) {
                Ok(IpcResponse::HistoryList { items }) => items,
                _ => {
                    let romaji = KopipeConfig::load_or_default().features.romaji_search;
                    let store = kopipe_store::Store::open_default()?;
                    store.search_history_with_romaji(&hq, romaji)?
                }
            };
            if as_json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                for (idx, item) in items.iter().enumerate() {
                    let preview = item
                        .text_content
                        .as_deref()
                        .unwrap_or("[binary]")
                        .replace('\n', " ");
                    let short: String = preview.chars().take(72).collect();
                    let pin_mark = if item.pinned { "*" } else { " " };
                    let app = item.source_app.as_deref().unwrap_or("-");
                    println!(
                        "{:>2}. {pin_mark} [{:<5}] ({app}) {short}  (id={})",
                        idx + 1,
                        item.kind.label(),
                        item.id
                    );
                }
            }
        }
        CommandArg::Export { id, output } => {
            let store = kopipe_store::Store::open_default()?;
            let item = match id {
                None => store
                    .search_history(&HistoryQuery {
                        limit: 1,
                        ..Default::default()
                    })?
                    .into_iter()
                    .next(),
                Some(ref raw) => {
                    if let Ok(idx) = raw.parse::<usize>()
                        && idx >= 1
                    {
                        store
                            .search_history(&HistoryQuery {
                                limit: idx,
                                ..Default::default()
                            })?
                            .into_iter()
                            .nth(idx - 1)
                    } else {
                        let ulid = ulid::Ulid::from_string(raw)?;
                        store.get_history_item(ulid)?
                    }
                }
            };
            let Some(item) = item else {
                anyhow::bail!("no matching clipboard item found");
            };
            let cfg = KopipeConfig::load_or_default();
            let export_dir = cfg.ui.resolved_export_dir();

            let (bytes, inferred_ext): (Vec<u8>, &'static str) =
                if let Some(ref hash) = item.blob_hash {
                    let blob_path = store.blobs().blob_path(hash);
                    let blob = std::fs::read(&blob_path)
                        .map_err(|_| anyhow::anyhow!("image blob missing on disk: {}", blob_path.display()))?;
                    let ext = if item.mime_types.iter().any(|m| m.contains("jpeg")) {
                        "jpg"
                    } else if item.mime_types.iter().any(|m| m.contains("webp")) {
                        "webp"
                    } else {
                        "png"
                    };
                    (blob, ext)
                } else {
                    let text = item.text_content.as_deref().unwrap_or("");
                    (text.as_bytes().to_vec(), kopipe_core::infer_text_extension(text))
                };

            let saved_path = match output {
                Some(path) => {
                    if let Some(parent) = path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(&path, &bytes)?;
                    path
                }
                None => kopipe_core::export_bytes_to_dir(&export_dir, inferred_ext, &bytes)?,
            };

            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "id": item.id.to_string(),
                        "kind": item.kind.as_str(),
                        "bytes": bytes.len(),
                        "path": saved_path.display().to_string(),
                    }))?
                );
            } else {
                println!("Exported {} bytes to {}", bytes.len(), saved_path.display());
            }
        }
        CommandArg::Get { id } => {
            let ulid = match id {
                Some(s) => Some(ulid::Ulid::from_string(&s)?),
                None => None,
            };
            let item = match send_request(&sock, &IpcRequest::GetItem { id: ulid }) {
                Ok(IpcResponse::HistoryItemDetail { item }) => item,
                _ => {
                    let store = kopipe_store::Store::open_default()?;
                    match ulid {
                        Some(u) => store.get_history_item(u)?,
                        None => store
                            .search_history(&HistoryQuery {
                                limit: 1,
                                ..Default::default()
                            })?
                            .into_iter()
                            .next(),
                    }
                }
            };
            let Some(item) = item else {
                anyhow::bail!("no matching clipboard item found");
            };
            if as_json {
                let blobs_root = kopipe_core::default_data_dir().join("blobs");
                let blob_path = item.blob_hash.as_deref().map(|h| {
                    kopipe_store::BlobStore::blob_path_in(&blobs_root, h)
                        .display()
                        .to_string()
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "id": item.id.to_string(),
                        "kind": item.kind.as_str(),
                        "source_app": item.source_app,
                        "hostname": item.hostname,
                        "pinned": item.pinned,
                        "use_count": item.use_count,
                        "byte_size": item.byte_size,
                        "text_content": item.text_content,
                        "blob_path": blob_path,
                        "image_width": item.image_width,
                        "image_height": item.image_height,
                        "created_at_ms": item.created_at_ms,
                        "last_used_at_ms": item.last_used_at_ms,
                    }))?
                );
            } else if let Some(text) = item.text_content {
                println!("{text}");
            } else if let Some(hash) = item.blob_hash {
                let blobs_root = kopipe_core::default_data_dir().join("blobs");
                let path = kopipe_store::BlobStore::blob_path_in(&blobs_root, &hash);
                println!("{}", path.display());
            }
        }
        CommandArg::Write {
            text,
            no_record,
            source_app,
        } => {
            let record = !no_record;
            let req = IpcRequest::WriteClipboard {
                text: text.clone(),
                record,
                source_app: Some(source_app.clone()),
            };
            kopipe_ipc::write_clipboard_or_local(&sock, &req, || {
                if record {
                    let store = kopipe_store::Store::open_default()?;
                    let entry = NewHistoryEntry {
                        source: Some(WindowContext {
                            address: None,
                            app_class: source_app,
                            title: "CLI Write".to_string(),
                        }),
                        kind: classify_text(&text),
                        mime_types: vec!["text/plain;charset=utf-8".to_string()],
                        byte_size: text.len() as u64,
                        content_hash: blake3::hash(text.as_bytes()).to_hex().to_string(),
                        text_content: Some(text.clone()),
                        blob_bytes: None,
                        image_width: None,
                        image_height: None,
                    };
                    daemon::record_entry(&store, &KopipeConfig::load()?, entry)?;
                }
                PlatformClipboardBackend.set_content(&ClipboardPayload::text(&text))
            })?;
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "bytes": text.len(),
                        "recorded": record,
                    }))?
                );
            } else {
                println!("Copied {} bytes to clipboard", text.len());
            }
        }
        CommandArg::Pin { id } => {
            let ulid = ulid::Ulid::from_string(&id)?;
            let pinned = LiveMcpBackend::default_live()
                .toggle_pin(ulid)?
                .ok_or_else(|| anyhow::anyhow!("clipboard item {ulid} not found"))?;
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "id": ulid.to_string(),
                        "pinned": pinned,
                    }))?
                );
            } else {
                println!(
                    "{} item {ulid}",
                    if pinned { "Pinned" } else { "Unpinned" }
                );
            }
        }
        CommandArg::ShellHistory { query, dir, limit } => {
            let cfg = KopipeConfig::load_or_default();
            let all = scan_shell_history(cfg.sources.shell_history_limit.max(limit));
            let combined_query = match dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(d) if query.trim().is_empty() => format!("dir:{d}"),
                Some(d) => format!("dir:{d} {}", query.trim()),
                None => query,
            };
            let matcher = kopipe_core::KopipeMatcher::with_romaji(
                &combined_query,
                cfg.features.romaji_search,
            );
            let entries: Vec<_> = all
                .into_iter()
                .filter(|e| {
                    matcher.is_empty()
                        || matcher.matches_shell_entry(
                            &e.command,
                            &e.shell,
                            e.cwd.as_deref(),
                            e.timestamp_ms,
                        )
                })
                .take(limit)
                .collect();
            if as_json {
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else {
                for (idx, e) in entries.iter().enumerate() {
                    let cwd_part = e
                        .cwd
                        .as_deref()
                        .map(|d| format!(" [{}]", shorten_display_dir(d)))
                        .unwrap_or_default();
                    println!(
                        "{:>2}. [{}]{} ({}x) {}",
                        idx + 1,
                        e.shell,
                        cwd_part,
                        e.frequency,
                        e.command
                    );
                }
            }
        }
        CommandArg::ShellInit { shell } => {
            print!("{}", shell_init_script(&shell)?);
        }
        CommandArg::ShellRecord { shell, cwd, cmd } => {
            record_shell_command(&cmd, &shell, cwd.as_deref())?;
        }
        CommandArg::Stats => {
            let summary = match send_request(&sock, &IpcRequest::Stats) {
                Ok(IpcResponse::Stats { summary }) => summary,
                _ => {
                    let store = kopipe_store::Store::open_default()?;
                    store.stats()?
                }
            };
            if as_json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!("Total items:   {}", summary.total_items);
                println!("Pinned items:  {}", summary.pinned_items);
                println!("Total bytes:   {}", summary.total_blob_bytes);
                println!("Sync records:  {}", summary.sync_record_count);
                if !summary.top_apps.is_empty() {
                    println!("Top apps:");
                    for (app, cnt) in summary.top_apps {
                        println!("  {:<24} {}", app, cnt);
                    }
                }
            }
        }
        CommandArg::Clear => {
            let (count, note) = mcp::request_or_local(
                &sock,
                &IpcRequest::ClearUnpinned,
                |reply| match reply {
                    IpcResponse::Cleared { count } => Some((count, "")),
                    _ => None,
                },
                |store| Ok((store.clear_unpinned()?, " (offline store)")),
            )?;
            println!("kopipe: moved {count} unpinned items to Trash{note}");
        }
        CommandArg::Snippet { action } => handle_snippet_cli(&sock, action, as_json)?,
        CommandArg::Bundle {
            action: BundleAction::Get { share_id, out },
        } => {
            // Check the global flag after parsing so --json can precede the subcommand.
            let output = match (as_json, out) {
                (true, out) => bundle::Output::Json { out },
                (false, None) => bundle::Output::Text,
                (false, Some(_)) => anyhow::bail!("--out requires --json"),
            };
            bundle::print_share(share_id, output)?;
        }
        CommandArg::Mcp { options, action } => {
            let options = options.with_defaults()?;
            match action {
                Some(McpAction::PrintConfig) => mcp::print_mcp_config(options)?,
                Some(McpAction::Install { target }) => mcp::install_mcp_config(&target, options)?,
                None => {
                    let server = mcp::McpServer::new(mcp::LiveMcpBackend::default_live(), options);
                    server.serve_stdio()?;
                }
            }
        }
        CommandArg::Secret { action } => handle_secret_cli(&sock, action, as_json)?,
        CommandArg::Hook { action } => match action {
            HookAction::Prompt { agent, text, copy } => hooks::handle_hook_event(
                &sock,
                hooks::HookKind::Prompt,
                &agent,
                text,
                copy.then_some(true),
            )?,
            HookAction::Response {
                agent,
                text,
                no_copy,
            } => hooks::handle_hook_event(
                &sock,
                hooks::HookKind::Response,
                &agent,
                text,
                no_copy.then_some(false),
            )?,
            HookAction::Install { target } => hooks::install_agent_hooks(&target)?,
        },
        CommandArg::Config { action } => handle_config_cli(&sock, action, as_json)?,
        CommandArg::Setup {
            mcp,
            no_service,
            no_bindings,
        } => setup::run_setup(mcp, no_service, no_bindings)?,
        CommandArg::Doctor => setup::run_doctor()?,
        CommandArg::Completion { shell } => {
            generate_completion(shell, &mut std::io::stdout());
        }
    }
    Ok(())
}

fn generate_completion(shell: Shell, out: &mut impl std::io::Write) {
    let mut cmd = Cli::command();
    clap_complete::generate(shell, &mut cmd, "kopipe", out);
}

fn read_secret_stdin() -> Result<String> {
    use std::io::{IsTerminal, Read};

    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        anyhow::bail!("--stdin requires a file or pipe to avoid showing the secret on screen");
    }
    let mut value = String::new();
    stdin
        .lock()
        .take(kopipe_ipc::MAX_IPC_LINE_BYTES + 1)
        .read_to_string(&mut value)
        .map_err(|_| anyhow::anyhow!("could not read UTF-8 secret from stdin"))?;
    if value.len() as u64 > kopipe_ipc::MAX_IPC_LINE_BYTES {
        anyhow::bail!("secret exceeds the IPC size limit");
    }
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    Ok(value)
}

/// The daemon scopes command approvals to this text, so it must always name the command.
fn exec_reason(env_key: &str, command: &[String], reason: Option<&str>) -> String {
    let note = reason.map(|reason| format!(" ({reason})")).unwrap_or_default();
    format!("inject env {env_key} into `{}`{note}", command.join(" "))
}

fn handle_secret_cli(sock: &std::path::Path, action: SecretAction, as_json: bool) -> Result<()> {
    match action {
        SecretAction::List { query } => {
            let secrets = match send_request(
                sock,
                &IpcRequest::ListSecrets {
                    query: query.clone(),
                },
            ) {
                Ok(IpcResponse::SecretList { secrets }) => secrets,
                _ => kopipe_store::Store::open_default()?.list_secrets(&query)?,
            };
            if as_json {
                println!("{}", serde_json::to_string_pretty(&secrets)?);
            } else if secrets.is_empty() {
                println!("No quarantined secrets.");
            } else {
                for (idx, sec) in secrets.iter().enumerate() {
                    let pin = if sec.pinned { " [pinned]" } else { "" };
                    println!(
                        "{:>2}. [{}] {}  {}  (id={}){}",
                        idx + 1,
                        sec.detector,
                        sec.label,
                        sec.masked_preview,
                        sec.id,
                        pin
                    );
                }
            }
        }
        SecretAction::Add {
            label,
            stdin,
            value,
        } => {
            let value = match (stdin, value) {
                (true, None) => read_secret_stdin()?,
                (false, Some(value)) => value,
                _ => anyhow::bail!("provide exactly one of --stdin or --value"),
            };
            if value.is_empty() || value.contains('\0') {
                anyhow::bail!("a secret must be nonempty and contain no NUL bytes");
            }
            let request = IpcRequest::AddSecret {
                label: label.clone(),
                value: value.clone(),
                source_app: Some("kopipe-cli".to_string()),
            };
            // JSON escaping can expand the request even when the input fits.
            if serde_json::to_vec(&request)?.len() as u64 > kopipe_ipc::MAX_IPC_LINE_BYTES {
                anyhow::bail!("secret request exceeds the IPC size limit");
            }
            let saved = match send_request_if_running(sock, &request) {
                Ok(Some(IpcResponse::SecretSaved { secret })) => secret,
                Ok(None) => kopipe_store::Store::open_default()?.record_secret(
                    label,
                    "manual".to_string(),
                    value,
                    Some("kopipe-cli".to_string()),
                    KopipeConfig::load_or_default().privacy.secret_ttl_hours,
                )?,
                Ok(Some(IpcResponse::Error { .. })) => anyhow::bail!("daemon rejected secret"),
                _ => anyhow::bail!("secret save unconfirmed, check the vault before retrying"),
            };
            if as_json {
                println!("{}", serde_json::to_string_pretty(&saved)?);
            } else {
                println!(
                    "Saved secret '{}' ({}) — id={}",
                    saved.label, saved.masked_preview, saved.id
                );
            }
        }
        SecretAction::Delete { id } => {
            let ulid = ulid::Ulid::from_string(&id)?;
            let deleted = mcp::request_or_local(
                sock,
                &IpcRequest::DeleteSecret { id: ulid },
                |reply| match reply {
                    IpcResponse::Deleted { deleted } => Some(deleted),
                    _ => None,
                },
                |store| store.delete_secret(ulid),
            )?;
            anyhow::ensure!(deleted, "secret {ulid} not found");
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({ "ok": true, "id": ulid.to_string() }))?
                );
            } else {
                println!("Deleted secret {ulid}");
            }
        }
        SecretAction::Get {
            id,
            requester,
            reason,
        } => {
            let ulid = ulid::Ulid::from_string(&id)?;
            let resp = send_request_with_timeout(
                sock,
                &IpcRequest::RequestSecretAccess {
                    id: ulid,
                    requester,
                    reason,
                },
                std::time::Duration::from_secs(35),
            )?;
            match resp {
                IpcResponse::SecretAccessGranted { item, decision } => {
                    if as_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "granted": true,
                                "decision": decision,
                                "id": item.id.to_string(),
                                "label": item.label,
                                "detector": item.detector,
                                "value": item.secret_value,
                            }))?
                        );
                    } else {
                        println!("{}", item.secret_value);
                    }
                }
                IpcResponse::SecretAccessDenied { reason } => {
                    anyhow::bail!("Secret access denied: {reason}");
                }
                IpcResponse::Error { message } => {
                    anyhow::bail!("Secret access error: {message}");
                }
                other => anyhow::bail!("Unexpected response: {other:?}"),
            }
        }
        SecretAction::Exec {
            envs,
            requester,
            reason,
            command,
        } => {
            let mut resolved_envs: Vec<(String, String)> = Vec::with_capacity(envs.len());
            for mapping in envs {
                let Some((env_key, id_str)) = mapping.split_once('=') else {
                    anyhow::bail!(
                        "invalid --env mapping '{mapping}' (expected KEY=<secret_ulid>)"
                    );
                };
                let env_key = env_key.trim();
                let ulid = ulid::Ulid::from_string(id_str.trim())?;
                let resp = send_request_with_timeout(
                    sock,
                    &IpcRequest::RequestSecretAccess {
                        id: ulid,
                        requester: requester.clone(),
                        reason: Some(exec_reason(env_key, &command, reason.as_deref())),
                    },
                    std::time::Duration::from_secs(35),
                )?;
                match resp {
                    IpcResponse::SecretAccessGranted { item, .. } => {
                        resolved_envs.push((env_key.to_string(), item.secret_value));
                    }
                    IpcResponse::SecretAccessDenied { reason } => {
                        anyhow::bail!("Secret access denied for {env_key}: {reason}");
                    }
                    IpcResponse::Error { message } => {
                        anyhow::bail!("Secret access error for {env_key}: {message}");
                    }
                    other => anyhow::bail!("Unexpected response: {other:?}"),
                }
            }

            let mut child = Command::new(&command[0]);
            child.args(&command[1..]);
            for (k, v) in resolved_envs {
                child.env(k, v);
            }
            let status = child.status()?;
            if !status.success() {
                std::process::exit(status.code().unwrap_or(1));
            }
        }
        SecretAction::Audit { limit } => {
            let records = match send_request(sock, &IpcRequest::ListSecretAudits { limit }) {
                Ok(IpcResponse::SecretAuditList { records }) => records,
                _ => kopipe_store::Store::open_default()?.list_secret_audits(limit)?,
            };
            if as_json {
                println!("{}", serde_json::to_string_pretty(&records)?);
            } else if records.is_empty() {
                println!("No secret access audit logs yet.");
            } else {
                for rec in records {
                    println!(
                        "[{}] requester={} decision={} secret='{}' ({})",
                        rec.created_at_ms,
                        rec.requester,
                        rec.decision,
                        rec.secret_label,
                        rec.secret_id
                    );
                }
            }
        }
    }
    Ok(())
}

fn notify_config_reload(sock: &std::path::Path) {
    let _ = send_request(sock, &IpcRequest::ReloadConfig);
    let _ = send_ui_command(&default_ui_socket_path(), &UiCommand::ReloadConfig);
}

fn handle_config_cli(sock: &std::path::Path, action: ConfigAction, as_json: bool) -> Result<()> {
    let path = kopipe_core::default_config_path();
    match action {
        ConfigAction::Path => {
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({ "path": path.display().to_string() }))?
                );
            } else {
                println!("{}", path.display());
            }
        }
        ConfigAction::Show => {
            let cfg = KopipeConfig::load()?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&cfg)?);
            } else {
                print!("{}", cfg.to_toml_string()?);
            }
        }
        ConfigAction::Get { key } => {
            let cfg = KopipeConfig::load()?;
            let val = cfg.get_key(&key)?;
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({ "key": key, "value": val }))?
                );
            } else {
                println!("{val}");
            }
        }
        ConfigAction::Set { key, value } => {
            let mut cfg = KopipeConfig::load()?;
            cfg.set_key(&key, &value)?;
            cfg.save()?;
            notify_config_reload(sock);
            println!("Updated {key} = {}", cfg.get_key(&key)?);
        }
        ConfigAction::Reset => {
            let cfg = KopipeConfig::default();
            cfg.save()?;
            notify_config_reload(sock);
            println!("Reset configuration to defaults at {}", path.display());
        }
        ConfigAction::Reload => {
            KopipeConfig::load()?;
            notify_config_reload(sock);
            println!("Reloaded configuration from {}", path.display());
        }
        ConfigAction::Edit => {
            if !path.exists() {
                KopipeConfig::default().save()?;
            }
            let default_editor = if cfg!(target_os = "windows") {
                "notepad"
            } else {
                "vi"
            };
            let editor = std::env::var("VISUAL")
                .or_else(|_| std::env::var("EDITOR"))
                .unwrap_or_else(|_| default_editor.to_string());
            let mut parts = editor.split_whitespace();
            let bin = parts.next().unwrap_or(default_editor);
            let args: Vec<&str> = parts.collect();
            let status = Command::new(bin).args(args).arg(&path).status()?;
            if !status.success() {
                anyhow::bail!("editor exited with status {status}");
            }
            // Validate TOML after editing
            let _ = KopipeConfig::load()?;
            notify_config_reload(sock);
            println!("Saved and reloaded {}", path.display());
        }
    }
    Ok(())
}

fn handle_snippet_cli(sock: &std::path::Path, action: SnippetAction, as_json: bool) -> Result<()> {
    match action {
        SnippetAction::List { query } => {
            let bundle = match send_request(sock, &IpcRequest::ListSnippets { query: query.clone() })
            {
                Ok(IpcResponse::SnippetList { bundle }) => bundle,
                _ => kopipe_store::Store::open_default()?.list_snippets(&query)?,
            };
            if as_json {
                println!("{}", serde_json::to_string_pretty(&bundle)?);
            } else {
                let folder_map: std::collections::HashMap<_, _> = bundle
                    .folders
                    .iter()
                    .map(|f| (f.id, f.name.as_str()))
                    .collect();
                for (idx, snip) in bundle.snippets.iter().enumerate() {
                    let folder = snip
                        .folder_id
                        .and_then(|id| folder_map.get(&id).copied())
                        .unwrap_or("General");
                    println!(
                        "{:>2}. [{}] {} ({}) — id={}",
                        idx + 1,
                        folder,
                        snip.title,
                        snip.body.replace('\n', " ").chars().take(48).collect::<String>(),
                        snip.id
                    );
                }
            }
        }
        SnippetAction::Add {
            title,
            body,
            folder,
            keyword,
        } => {
            let saved = LiveMcpBackend::default_live().save_snippet(folder, title, body, keyword)?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&saved)?);
            } else {
                println!("Saved snippet '{}' (id={})", saved.title, saved.id);
            }
        }
        SnippetAction::Delete { id } => {
            let ulid = ulid::Ulid::from_string(&id)?;
            let deleted = LiveMcpBackend::default_live().delete_snippet(ulid)?;
            anyhow::ensure!(deleted, "snippet {ulid} not found");
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({ "ok": true, "id": ulid.to_string() }))?
                );
            } else {
                println!("Deleted snippet {ulid}");
            }
        }
        SnippetAction::Import { path } => {
            let raw = fs::read_to_string(&path)?;
            let parsed = kopipe_core::parse_snippet_import(&raw)?;
            let count = kopipe_store::Store::open_default()?.import_snippets(&parsed)?;
            println!("Imported {count} snippets from {}", path.display());
        }
    }
    Ok(())
}

fn toggle_ui() -> Result<()> {
    let ui_sock = default_ui_socket_path();
    if matches!(send_ui_command(&ui_sock, &UiCommand::Toggle), Ok(UiResponse::Ok)) {
        return Ok(());
    }

    // Legacy fallback: close any one-shot UI process tracked by PID file.
    let pid_path = default_ui_pid_path();
    if let Ok(raw) = fs::read_to_string(&pid_path)
        && let Ok(pid) = raw.trim().parse::<u32>()
    {
        #[cfg(unix)]
        {
            // A crashed popup leaves its file behind, and the system can reuse the PID.
            if fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|name| name.trim() == "kopipe") {
                let _ = Command::new("kill").arg(pid.to_string()).status();
                let _ = fs::remove_file(&pid_path);
                return Ok(());
            }
        }
        #[cfg(windows)]
        {
            // A crashed popup leaves its file behind, and Windows can reuse the PID.
            let is_kopipe = Command::new("tasklist")
                .args(["/NH", "/FI", &format!("PID eq {pid}"), "/FI", "IMAGENAME eq kopipe.exe"])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("kopipe.exe"));
            let _ = fs::remove_file(&pid_path);
            if is_kopipe
                && Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/F"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            {
                return Ok(());
            }
        }
    }

    // Cold start: spawn `kopipe ui` which opens immediately and stays resident.
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg("ui")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.spawn()?;
    Ok(())
}

fn handle_pick_color(sock: &std::path::Path, fmt: ColorFormat, reopen_ui: bool) -> Result<()> {
    let picker = PlatformColorPickerBackend;
    let Some(color) = picker.pick_color()? else {
        return Ok(());
    };
    let formatted = color.format_as(fmt);
    let hex = color.to_hex();

    if send_request(sock, &IpcRequest::RecordColor { hex: hex.clone() }).is_err() {
        let store = kopipe_store::Store::open_default()?;
        let _ = store.record_history(NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: if cfg!(target_os = "linux") {
                    "hyprpicker".to_string()
                } else {
                    "color-picker".to_string()
                },
                title: "Color Picker".to_string(),
            }),
            kind: ContentKind::Color,
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            byte_size: hex.len() as u64,
            content_hash: blake3::hash(hex.as_bytes()).to_hex().to_string(),
            text_content: Some(hex),
            blob_bytes: None,
            image_width: None,
            image_height: None,
        });
    }

    // Only the daemon can tell its watcher that this write is not a new copy.
    let req = IpcRequest::WriteClipboard {
        text: formatted.clone(),
        record: false,
        source_app: None,
    };
    let copied = kopipe_ipc::write_clipboard_or_local(sock, &req, || {
        PlatformClipboardBackend.set_content(&ClipboardPayload::text(&formatted))
    });
    println!("{formatted}");

    if reopen_ui {
        let ui_sock = default_ui_socket_path();
        if !matches!(
            send_ui_command(
                &ui_sock,
                &UiCommand::Open {
                    tab: "colors".to_string(),
                },
            ),
            Ok(UiResponse::Ok)
        ) && let Ok(exe) = std::env::current_exe()
        {
            let _ = Command::new(exe).args(["ui", "--tab", "colors"]).spawn();
        }
    }
    Ok(copied?)
}

fn handle_ocr(
    sock: &std::path::Path,
    file: Option<std::path::PathBuf>,
    as_json: bool,
) -> Result<()> {
    let (img_path, cleanup_tmp) = if let Some(path) = file {
        (path, false)
    } else {
        let tmp = std::env::temp_dir().join(format!("kopipe-ocr-{}.png", ulid::Ulid::new()));
        #[cfg(target_os = "macos")]
        {
            let status = Command::new("screencapture")
                .args(["-i", &tmp.to_string_lossy()])
                .status()?;
            if !status.success() || !tmp.exists() {
                return Ok(());
            }
        }
        #[cfg(target_os = "windows")]
        {
            let ps_script = format!(
                "Add-Type -AssemblyName System.Windows.Forms; $img = [System.Windows.Forms.Clipboard]::GetImage(); if ($null -eq $img) {{ exit 1 }}; $img.Save('{}', [System.Drawing.Imaging.ImageFormat]::Png)",
                tmp.display().to_string().replace('\'', "''")
            );
            let status = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
                .status();
            if !status.is_ok_and(|s| s.success()) || !tmp.exists() {
                anyhow::bail!(
                    "no image in clipboard for OCR (capture a region with Win+Shift+S first, or pass `kopipe ocr --file <image.png>`)"
                );
            }
        }
        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            let slurp = Command::new("slurp").output().map_err(|e| {
                anyhow::anyhow!("slurp not found (install slurp & grim for screen OCR): {e}")
            })?;
            if !slurp.status.success() {
                return Ok(());
            }
            let geom = String::from_utf8_lossy(&slurp.stdout).trim().to_string();
            if geom.is_empty() {
                return Ok(());
            }
            let status = Command::new("grim")
                .args(["-g", &geom, &tmp.to_string_lossy()])
                .status()
                .map_err(|e| anyhow::anyhow!("grim not found (install grim for screen OCR): {e}"))?;
            if !status.success() || !tmp.exists() {
                anyhow::bail!("grim failed to capture screen region");
            }
        }
        (tmp, true)
    };

    let text = kopipe_ui::ocr_image_file(&img_path);
    if cleanup_tmp {
        let _ = fs::remove_file(&img_path);
    }
    let text = text?;
    if text.is_empty() {
        if as_json {
            println!("{}", serde_json::to_string_pretty(&json!({ "text": "" }))?);
        } else {
            eprintln!("kopipe ocr: no text detected");
        }
        return Ok(());
    }

    let req = IpcRequest::WriteClipboard {
        text: text.clone(),
        record: true,
        source_app: Some("kopipe-ocr".to_string()),
    };
    kopipe_ipc::write_clipboard_or_local(sock, &req, || {
        PlatformClipboardBackend.set_content(&ClipboardPayload::text(&text))
    })?;

    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": true,
                "chars": text.chars().count(),
                "text": text,
            }))?
        );
    } else {
        println!("{text}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_approval_scope_always_names_the_command() {
        let scope = |command: &str| exec_reason("T", &[command.into()], Some("deploy"));
        assert_eq!(scope("./deploy.sh"), "inject env T into `./deploy.sh` (deploy)");
        assert_ne!(scope("./deploy.sh"), scope("curl"));
        assert_eq!(exec_reason("T", &["a".into(), "b".into()], None), "inject env T into `a b`");
    }

    #[test]
    fn generates_bash_and_zsh_completions() {
        let mut bash_buf = Vec::new();
        generate_completion(Shell::Bash, &mut bash_buf);
        let bash = String::from_utf8(bash_buf).expect("valid utf-8 bash completion");
        assert!(bash.contains("_kopipe"));
        assert!(bash.contains("toggle"));
        assert!(bash.contains("completion"));

        let mut zsh_buf = Vec::new();
        generate_completion(Shell::Zsh, &mut zsh_buf);
        let zsh = String::from_utf8(zsh_buf).expect("valid utf-8 zsh completion");
        assert!(zsh.contains("#compdef kopipe"));
        assert!(zsh.contains("toggle"));
        assert!(zsh.contains("completion"));
    }
}
