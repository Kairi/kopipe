mod daemon;
mod mcp;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ColorFormat, ColorPickerBackend, ContentKind, HistoryQuery,
    KopipeConfig, NewHistoryEntry, WindowContext, WindowContextBackend,
};
use kopipe_ipc::{
    IpcRequest, IpcResponse, default_socket_path, default_ui_pid_path, send_request,
};
use kopipe_platform_linux::{HyprlandBackend, HyprpickerBackend, WaylandClipboardBackend};
use kopipe_ui::CategoryTab;
use std::fs;
use std::process::Command;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "kopipe",
    about = "Fast Rust + GPUI clipboard manager for Wayland / Hyprland / Omarchy"
)]
struct Cli {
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
    Text,
    Images,
    Links,
    Files,
    Colors,
}

impl From<CliInitialTab> for CategoryTab {
    fn from(v: CliInitialTab) -> Self {
        match v {
            CliInitialTab::All => CategoryTab::All,
            CliInitialTab::Pinned => CategoryTab::Pinned,
            CliInitialTab::Snippets => CategoryTab::Snippets,
            CliInitialTab::Text => CategoryTab::Text,
            CliInitialTab::Images => CategoryTab::Images,
            CliInitialTab::Links => CategoryTab::Links,
            CliInitialTab::Files => CategoryTab::Files,
            CliInitialTab::Colors => CategoryTab::Colors,
        }
    }
}

#[derive(Debug, Subcommand)]
enum CommandArg {
    /// Launch the GPUI overlay popup
    Ui {
        /// Initial category tab to open
        #[arg(long, value_enum, default_value_t = CliInitialTab::All)]
        tab: CliInitialTab,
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
    /// Search clipboard history from the terminal (supports Romaji -> Japanese/Kanji)
    Search {
        /// Search query (supports English, Japanese, and Romaji)
        #[arg(default_value = "")]
        query: String,
        /// Show only pinned items
        #[arg(long)]
        pinned: bool,
        /// Maximum items to display
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },
    /// Show Atuin-style clipboard statistics
    Stats,
    /// Clear all unpinned history items
    Clear,
    /// Manage reusable snippets (supports JSON and Clipy XML import)
    Snippet {
        #[command(subcommand)]
        action: SnippetAction,
    },
    /// Run a stdio MCP server (Atuin-inspired) so AI agents can read & write clipboard history
    Mcp {
        /// Restrict MCP server to read-only tools (disable clipboard_write and snippet_save)
        #[arg(long)]
        read_only: bool,
        #[command(subcommand)]
        action: Option<McpAction>,
    },
}

#[derive(Debug, Subcommand)]
enum McpAction {
    /// Print ready-to-paste MCP client configuration JSON
    PrintConfig,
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

    // MCP uses stdout exclusively for JSON-RPC 2.0 frames, so route logs to stderr.
    let default_filter = "kopipe=info,kopipe_core=info,kopipe_platform_linux=info,kopipe_store=info,kopipe_ui=info,gpui=error,gpui_component=error,gpui_renderer_wgpu=error,gpui_platform_linux=error";
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(default_filter)),
        )
        .init();

    let sock = default_socket_path();

    match cli.command {
        CommandArg::Ui { tab } => {
            let hypr = HyprlandBackend::new(KopipeConfig::default());
            let target_window = hypr.active_window().ok().flatten();
            let pid_path = default_ui_pid_path();
            let _ = fs::write(&pid_path, std::process::id().to_string());
            kopipe_ui::run_ui(target_window, tab.into());
            let _ = fs::remove_file(&pid_path);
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
        CommandArg::Pause => match send_request(&sock, &IpcRequest::Pause) {
            Ok(IpcResponse::Ok) => println!("kopipe: paused (incognito mode)"),
            Ok(other) => println!("kopipe: unexpected response: {other:?}"),
            Err(err) => eprintln!("kopipe daemon not running: {err}"),
        },
        CommandArg::Resume => match send_request(&sock, &IpcRequest::Resume) {
            Ok(IpcResponse::Ok) => println!("kopipe: resumed"),
            Ok(other) => println!("kopipe: unexpected response: {other:?}"),
            Err(err) => eprintln!("kopipe daemon not running: {err}"),
        },
        CommandArg::Status => match send_request(&sock, &IpcRequest::Status) {
            Ok(IpcResponse::Status {
                paused,
                history_count,
                pinned_count,
                sync_record_count,
                hostname,
                ..
            }) => {
                println!(
                    "kopipe daemon: {} | host={} | items={} (pinned={}) | sync_records={}",
                    if paused { "PAUSED" } else { "RUNNING" },
                    hostname,
                    history_count,
                    pinned_count,
                    sync_record_count
                );
            }
            Ok(other) => println!("kopipe: unexpected response: {other:?}"),
            Err(_) => {
                let palette = kopipe_platform_linux::load_omarchy_theme();
                println!(
                    "kopipe daemon: OFFLINE | socket={} | theme={}",
                    sock.display(),
                    palette.name
                );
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
                    let store = kopipe_store::Store::open_default()?;
                    store.search_history(&hq)?
                }
            };
            for (idx, item) in items.iter().enumerate() {
                let preview = item
                    .text_content
                    .as_deref()
                    .unwrap_or("[binary]")
                    .replace('\n', " ");
                let short: String = preview.chars().take(72).collect();
                let pin_mark = if item.pinned { "*" } else { " " };
                let app = item.source_app.as_deref().unwrap_or("-");
                println!("{:>2}. {pin_mark} [{:<5}] ({app}) {short}", idx + 1, item.kind.label());
            }
        }
        CommandArg::Stats => {
            let summary = match send_request(&sock, &IpcRequest::Stats) {
                Ok(IpcResponse::Stats { summary }) => summary,
                _ => {
                    let store = kopipe_store::Store::open_default()?;
                    store.stats()?
                }
            };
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
        CommandArg::Clear => match send_request(&sock, &IpcRequest::ClearUnpinned) {
            Ok(IpcResponse::Cleared { count }) => {
                println!("kopipe: cleared {count} unpinned items");
            }
            Ok(other) => println!("kopipe: unexpected response: {other:?}"),
            Err(_) => {
                let store = kopipe_store::Store::open_default()?;
                let count = store.clear_unpinned()?;
                println!("kopipe: cleared {count} unpinned items (offline store)");
            }
        },
        CommandArg::Snippet { action } => handle_snippet_cli(&sock, action)?,
        CommandArg::Mcp { read_only, action } => match action {
            Some(McpAction::PrintConfig) => mcp::print_mcp_config(read_only)?,
            None => {
                let server = mcp::McpServer::new(mcp::LiveMcpBackend::default_live(), read_only);
                server.serve_stdio()?;
            }
        },
    }
    Ok(())
}

fn handle_snippet_cli(sock: &std::path::Path, action: SnippetAction) -> Result<()> {
    match action {
        SnippetAction::List { query } => {
            let bundle = match send_request(sock, &IpcRequest::ListSnippets { query: query.clone() })
            {
                Ok(IpcResponse::SnippetList { bundle }) => bundle,
                _ => kopipe_store::Store::open_default()?.list_snippets(&query)?,
            };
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
        SnippetAction::Add {
            title,
            body,
            folder,
            keyword,
        } => {
            let req = IpcRequest::UpsertSnippet {
                id: None,
                folder_name: folder.clone(),
                title: title.clone(),
                body: body.clone(),
                shortcut_keyword: keyword.clone(),
            };
            let saved = match send_request(sock, &req) {
                Ok(IpcResponse::SnippetSaved { snippet }) => snippet,
                _ => kopipe_store::Store::open_default()?.upsert_snippet(
                    None,
                    folder.as_deref(),
                    title,
                    body,
                    keyword,
                )?,
            };
            println!("Saved snippet '{}' (id={})", saved.title, saved.id);
        }
        SnippetAction::Delete { id } => {
            let ulid = ulid::Ulid::from_string(&id)?;
            if send_request(sock, &IpcRequest::DeleteSnippet { id: ulid }).is_err() {
                kopipe_store::Store::open_default()?.delete_snippet(ulid)?;
            }
            println!("Deleted snippet {ulid}");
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
    let pid_path = default_ui_pid_path();
    if let Ok(raw) = fs::read_to_string(&pid_path)
        && let Ok(pid) = raw.trim().parse::<u32>()
    {
        let proc_dir = format!("/proc/{pid}");
        if std::path::Path::new(&proc_dir).exists() {
            let _ = Command::new("kill").arg(pid.to_string()).status();
            let _ = fs::remove_file(&pid_path);
            return Ok(());
        }
    }

    let exe = std::env::current_exe()?;
    Command::new(exe).arg("ui").spawn()?;
    Ok(())
}

fn handle_pick_color(sock: &std::path::Path, fmt: ColorFormat, reopen_ui: bool) -> Result<()> {
    let picker = HyprpickerBackend;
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
                app_class: "hyprpicker".to_string(),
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

    let _ = WaylandClipboardBackend.set_content(&ClipboardPayload::text(&formatted));
    println!("{formatted}");

    if reopen_ui {
        let exe = std::env::current_exe()?;
        let _ = Command::new(exe).args(["ui", "--tab", "colors"]).spawn();
    }
    Ok(())
}
