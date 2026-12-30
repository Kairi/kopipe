mod bundle;
mod cli_args;
mod cli_commands;
mod daemon;
mod hooks;
mod http_util;
mod mcp;
mod mcp_http;
mod pairing;
mod setup;
mod sync;

use anyhow::Result;
use clap::Parser;
use kopipe_core::{HistoryQuery, KopipeConfig, WindowContextBackend};
use kopipe_ipc::{
    IpcRequest, IpcResponse, UiCommand, UiResponse, default_socket_path, default_ui_socket_path,
    send_request, send_ui_command,
};
use kopipe_platform::{
    PlatformWindowBackend, record_shell_command, shell_init_script, shorten_display_dir,
};
use kopipe_ui::CategoryTab;
use mcp::{LiveMcpBackend, McpBackend as _};
use serde_json::json;
use tracing_subscriber::EnvFilter;

use cli_args::*;
use cli_commands::*;

fn main() -> Result<()> {
    let cli = Cli::parse();

    // Ultra-fast path for `kopipe toggle` and `kopipe completion`:
    // skip tracing_subscriber setup so toggle is instant and completion stdout stays clean.
    match &cli.command {
        CommandArg::Toggle { details } => return toggle_ui(*details),
        CommandArg::Completion { shell } => {
            return generate_completion(*shell, &mut std::io::stdout().lock());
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
            details,
            welcome,
        } => {
            let tab = CategoryTab::from_str_name(&tab);
            if !one_shot {
                let ui_sock = default_ui_socket_path();
                if background && !welcome {
                    if send_ui_command(&ui_sock, &UiCommand::Ping).is_ok() {
                        return Ok(());
                    }
                    return kopipe_ui::run_ui_server(None, false, None);
                }
                let command = if welcome {
                    UiCommand::OpenWelcome
                } else {
                    UiCommand::Open { tab: tab.as_str().to_string() }
                };
                if matches!(send_ui_command(&ui_sock, &command), Ok(UiResponse::Ok)) {
                    return Ok(());
                }
            }
            let backend = PlatformWindowBackend::new(KopipeConfig::load_or_default());
            let target_window = backend.active_window().ok().flatten();
            if welcome {
                kopipe_ui::run_ui_welcome(target_window, one_shot)?;
            } else if one_shot {
                kopipe_ui::run_ui(target_window, tab)?;
            } else {
                kopipe_ui::run_ui_server(Some(tab), details, target_window)?;
            }
        }
        CommandArg::Toggle { details } => {
            toggle_ui(details)?;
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
            let bytes = text.len();
            LiveMcpBackend::default_live().write_clipboard(text, record, Some(source_app))?;
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "bytes": bytes,
                        "recorded": record,
                    }))?
                );
            } else {
                println!("Copied {bytes} bytes to clipboard");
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
            let query = mcp::shell_query(&query, dir.as_deref());
            let entries = LiveMcpBackend::default_live().search_shell_history(&query, limit, &cfg)?;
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
            if kopipe_core::contains_private_command(&cmd) {
                return Ok(());
            }
            if let Ok(cfg) = KopipeConfig::load()
                && cfg.sync.enabled
                && cfg.sync.sync_shell_history
            {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                if let Ok(store) = kopipe_store::Store::open_default() {
                    let _ = store.record_shell_sync_event(
                        cmd,
                        shell,
                        cwd,
                        ts,
                        &cfg.privacy,
                    );
                }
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
            println!("kopipe: moved {count} unpinned items to the Bin{note}");
        }
        CommandArg::Snippet { action } => handle_snippet_cli(&sock, action, as_json)?,
        CommandArg::Bundle { action } => match action {
            BundleAction::Get { share_id, out } => {
                // Check the global flag after parsing so --json can precede the subcommand.
                let output = match (as_json, out) {
                    (true, out) => bundle::Output::Json { out },
                    (false, None) => bundle::Output::Text,
                    (false, Some(_)) => anyhow::bail!("--out requires --json"),
                };
                bundle::print_share(share_id, output)?;
            }
            BundleAction::Export { share_id, out } => bundle::export_share(share_id, out, as_json)?,
            BundleAction::List => bundle::list_bundles(as_json)?,
            BundleAction::Revoke { id } => bundle::revoke_share(id, as_json)?,
        },
        CommandArg::Mcp { options, action } => {
            let options = options.with_defaults()?;
            match action {
                Some(McpAction::PrintConfig { tailscale: true }) => {
                    let cfg = KopipeConfig::load_or_default();
                    mcp_http::print_tailscale_mcp_config(&mcp_http::TailscaleMcpConfig {
                        bind: cfg.mcp.tailscale_bind,
                        port: cfg.mcp.tailscale_port,
                        auth_token: cfg.mcp.tailscale_auth_token,
                        read_only: options.read_only || cfg.mcp.tailscale_read_only,
                        bundle_only: options.bundle_only || cfg.mcp.tailscale_bundle_only,
                    });
                }
                Some(McpAction::PrintConfig { tailscale: false }) => mcp::print_mcp_config(options)?,
                Some(McpAction::Install { target }) => mcp::install_mcp_config(&target, options)?,
                Some(McpAction::Serve { bind, port, token }) => {
                    let cfg = KopipeConfig::load_or_default();
                    let http_cfg = mcp_http::TailscaleMcpConfig {
                        bind: bind.unwrap_or(cfg.mcp.tailscale_bind),
                        port: port.unwrap_or(cfg.mcp.tailscale_port),
                        auth_token: token.unwrap_or(cfg.mcp.tailscale_auth_token),
                        read_only: options.read_only || cfg.mcp.tailscale_read_only,
                        bundle_only: options.bundle_only || cfg.mcp.tailscale_bundle_only,
                    };
                    mcp_http::run_tailscale_mcp_server(
                        http_cfg,
                        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    )?;
                }
                None => {
                    let server = mcp::McpServer::new(mcp::LiveMcpBackend::default_live(), options);
                    server.serve_stdio()?;
                }
            }
        }
        CommandArg::Sync { action } => handle_sync_cli(action, as_json)?,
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
            no_ui,
        } => setup::run_setup(mcp, no_service, no_bindings, no_ui)?,
        CommandArg::Doctor => setup::run_doctor()?,
        CommandArg::Completion { shell } => {
            generate_completion(shell, &mut std::io::stdout().lock())?
        }
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_can_open_in_the_resident_ui_or_once() {
        for one_shot in [false, true] {
            let mut args = vec!["kopipe", "ui", "--welcome"];
            if one_shot {
                args.push("--one-shot");
            }
            assert!(matches!(
                Cli::try_parse_from(args).unwrap().command,
                CommandArg::Ui { welcome: true, one_shot: once, .. } if once == one_shot
            ));
        }
    }

    #[test]
    fn ui_accepts_every_configured_tab_and_rejects_typos() {
        assert_eq!(CategoryTab::ALL.map(CategoryTab::as_str), kopipe_core::ALL_TAB_IDS);
        for name in kopipe_core::ALL_TAB_IDS {
            assert!(Cli::try_parse_from(["kopipe", "ui", "--tab", name]).is_ok(), "{name}");
            assert_eq!(CategoryTab::from_str_name(name).as_str(), name);
        }
        assert!(Cli::try_parse_from(["kopipe", "ui", "--tab", "lateer"]).is_err());
    }

    #[test]
    fn command_approval_scope_always_names_the_command() {
        let scope = |command: &str| exec_reason("T", &[command.into()], Some("deploy"));
        assert_eq!(scope("./deploy.sh"), "inject env T into `./deploy.sh` (deploy)");
        assert_ne!(scope("./deploy.sh"), scope("curl"));
        assert_eq!(exec_reason("T", &["a".into(), "b".into()], None), "inject env T into `a b`");
    }

    #[test]
    fn generates_bash_and_zsh_completions() {
        use clap_complete::Shell;
        let mut bash_buf = Vec::new();
        generate_completion(Shell::Bash, &mut bash_buf).unwrap();
        let bash = String::from_utf8(bash_buf).expect("valid utf-8 bash completion");
        assert!(bash.contains("_kopipe"));
        assert!(bash.contains("toggle"));
        assert!(bash.contains("completion"));
        assert!(!bash.contains("$(compgen "));

        let mut zsh_buf = Vec::new();
        generate_completion(Shell::Zsh, &mut zsh_buf).unwrap();
        let zsh = String::from_utf8(zsh_buf).expect("valid utf-8 zsh completion");
        assert!(zsh.contains("#compdef kopipe"));
        assert!(zsh.contains("toggle"));
        assert!(zsh.contains("completion"));
    }
}
