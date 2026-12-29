use crate::cli_args::{Cli, ConfigAction, SecretAction, SnippetAction, SyncAction, SyncKeyAction};
use crate::mcp::{LiveMcpBackend, McpBackend as _};
use crate::{daemon, mcp, sync};
use anyhow::Result;
use clap::CommandFactory;
use clap_complete::Shell;
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ColorFormat, ColorPickerBackend, KopipeConfig,
    UiLanguage,
};
use kopipe_ipc::{
    IpcRequest, IpcResponse, UiCommand, UiResponse, default_socket_path, default_ui_socket_path,
    one_shot_socket_path, send_request, send_request_if_running, send_request_with_timeout,
    send_ui_command,
};
use kopipe_platform::{PlatformClipboardBackend, PlatformColorPickerBackend};
use serde_json::json;
use std::fs;
use std::process::Command;

pub(crate) fn generate_completion(shell: Shell, out: &mut impl std::io::Write) -> Result<()> {
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "kopipe", &mut script);
    if shell != Shell::Bash {
        out.write_all(&script)?;
        return Ok(());
    }

    // shortcut: adapt clap_complete's Bash assignments until it preserves filenames with spaces and globs.
    out.write_all(
        br#"_kopipe_candidates() {
    local candidate
    COMPREPLY=()
    if [[ $1 == -f ]]; then
        compopt -o filenames 2>/dev/null || true
    fi
    while IFS= read -r candidate; do
        COMPREPLY+=("$candidate")
    done < <(compgen "$@")
}
"#,
    )?;
    for line in std::str::from_utf8(&script)?.lines() {
        if let Some((indent, value)) = line.split_once("COMPREPLY=(")
            && let Some(value) = value.strip_suffix(')')
            && let Some(args) = value.trim().strip_prefix("$(compgen ")
            && let Some(args) = args.strip_suffix(')')
        {
            writeln!(out, "{indent}_kopipe_candidates {args}")?;
        } else {
            writeln!(out, "{line}")?;
        }
    }
    Ok(())
}

pub(crate) fn read_secret_stdin() -> Result<String> {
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
pub(crate) fn exec_reason(env_key: &str, command: &[String], reason: Option<&str>) -> String {
    let note = reason.map(|reason| format!(" ({reason})")).unwrap_or_default();
    format!("inject env {env_key} into `{}`{note}", command.join(" "))
}

pub(crate) fn handle_secret_cli(sock: &std::path::Path, action: SecretAction, as_json: bool) -> Result<()> {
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
                Ok(None) => {
                    let cfg = KopipeConfig::load()?;
                    kopipe_store::Store::open_default()?.record_secret(
                        label,
                        "manual".to_string(),
                        value,
                        Some("kopipe-cli".to_string()),
                        cfg.privacy.secret_ttl_hours,
                    )?
                }
                // The daemon's message is not shown because it could contain the value.
                Ok(Some(IpcResponse::Error { .. })) => {
                    anyhow::bail!("daemon rejected secret, run `kopipe doctor` to check the config and Vault key")
                }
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
                    session: String::new(),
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
                        session: String::new(),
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
        SecretAction::KeyStatus => {
            let store = kopipe_store::Store::open_default()?;
            let status = store.vault_key_status();
            if as_json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                println!("Vault key storage:");
                println!("  policy:            {}", status.policy.as_str());
                println!("  active location:   {}", status.location.as_str());
                println!("  usable under policy: {}", status.usable);
                if status.conflict {
                    println!(
                        "  WARNING:           CONFLICT — OS keyring and key file contain different keys"
                    );
                }
                println!(
                    "  OS keyring:        {} (has_key={})",
                    if status.keyring_available { "available" } else { "unavailable" },
                    status.keyring_has_key
                );
                println!("  file exists:       {}", status.file_exists);
                println!(
                    "  fingerprint:       {}",
                    status.fingerprint.as_deref().unwrap_or("(not initialized)")
                );
                println!("  fallback path:     {}", status.file_path.display());
            }
        }
        SecretAction::ExportKey => {
            let store = kopipe_store::Store::open_default()?;
            let exported = store.export_vault_key()?;
            let status = store.vault_key_status();
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "key": exported,
                        "fingerprint": status.fingerprint,
                        "location": status.location.as_str(),
                    }))?
                );
            } else {
                println!("{exported}");
            }
        }
        SecretAction::ImportKey { stdin, value } => {
            let raw = match (stdin, value) {
                (true, None) => read_secret_stdin()?,
                (false, Some(v)) => v,
                _ => anyhow::bail!("provide exactly one of --stdin or --value"),
            };
            let store = kopipe_store::Store::open_default()?;
            let loc = store.import_vault_key(&raw)?;
            let status = store.vault_key_status();
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "location": loc.as_str(),
                        "fingerprint": status.fingerprint,
                    }))?
                );
            } else {
                println!(
                    "Imported Vault key (location={}, fingerprint={})",
                    loc.as_str(),
                    status.fingerprint.as_deref().unwrap_or("unknown")
                );
            }
        }
        SecretAction::MigrateKey { target } => {
            let policy: kopipe_core::VaultKeyStorage = target.into();
            let mut cfg = KopipeConfig::load()?;
            let store = kopipe_store::Store::open_default()?;
            let status = store.migrate_vault_key(policy)?;
            cfg.privacy.vault_key_storage = policy;
            cfg.save()?;
            notify_config_reload(sock);
            if as_json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                println!(
                    "Migrated Vault key (policy={}, location={}, file_exists={})",
                    status.policy.as_str(),
                    status.location.as_str(),
                    status.file_exists
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn notify_config_reload(sock: &std::path::Path) {
    let _ = send_request(sock, &IpcRequest::ReloadConfig);
    let _ = send_ui_command(&default_ui_socket_path(), &UiCommand::ReloadConfig);
}

pub(crate) fn handle_config_cli(sock: &std::path::Path, action: ConfigAction, as_json: bool) -> Result<()> {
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
            let before = KopipeConfig::load()?;
            let mut cfg = before.clone();
            cfg.set_key(&key, &value)?;
            save_with_changed_shortcuts(&before, &cfg)?;
            notify_config_reload(sock);
            println!("Updated {key} = {}", cfg.get_key(&key)?);
        }
        ConfigAction::Reset => {
            let cfg = KopipeConfig::default();
            // A file that cannot be read has no known shortcuts to move.
            if let Ok(before) = KopipeConfig::load() {
                save_with_changed_shortcuts(&before, &cfg)?;
            } else {
                cfg.save()?;
            }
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
            let before = KopipeConfig::load().ok();
            let default_editor = if cfg!(target_os = "windows") {
                "notepad"
            } else {
                "vi"
            };
            let status = kopipe_core::editor_command(default_editor)?.arg(&path).status()?;
            if !status.success() {
                anyhow::bail!("editor exited with status {status}");
            }
            // Validate TOML after editing
            let cfg = KopipeConfig::load()?;
            notify_config_reload(sock);
            println!("Saved and reloaded {}", path.display());
            if let Some(before) = before {
                bind_changed_shortcuts(&before, &cfg)?;
            }
        }
    }
    Ok(())
}

fn save_with_changed_shortcuts(before: &KopipeConfig, cfg: &KopipeConfig) -> Result<()> {
    if !kopipe_platform::change_shortcuts_and_save(&before.shortcuts, &cfg.shortcuts, false, || {
        cfg.save()
    })? {
        println!("[INFO] kopipe binds shortcuts on Hyprland and Sway. Assign the keys in your desktop's settings.");
    }
    Ok(())
}

fn bind_changed_shortcuts(before: &KopipeConfig, cfg: &KopipeConfig) -> Result<()> {
    if !kopipe_platform::change_shortcuts(&before.shortcuts, &cfg.shortcuts)? {
        println!("[INFO] kopipe binds shortcuts on Hyprland and Sway. Assign the keys in your desktop's settings.");
    }
    Ok(())
}

pub(crate) fn handle_snippet_cli(sock: &std::path::Path, action: SnippetAction, as_json: bool) -> Result<()> {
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

pub(crate) fn toggle_ui(details: bool) -> Result<()> {
    // Let the window handle unsaved edits, including in standalone mode.
    if matches!(send_ui_command(&one_shot_socket_path(), &UiCommand::Close), Ok(UiResponse::Ok))
        || matches!(send_ui_command(&default_ui_socket_path(), &UiCommand::Toggle { details }), Ok(UiResponse::Ok))
    {
        return Ok(());
    }

    // Cold start: spawn `kopipe ui` which opens immediately and stays resident.
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg("ui")
        .args(details.then_some("--details"))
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

pub(crate) fn handle_pick_color(sock: &std::path::Path, fmt: ColorFormat, reopen_ui: bool) -> Result<()> {
    let picker = PlatformColorPickerBackend;
    let Some(color) = picker.pick_color()? else {
        return Ok(());
    };
    let formatted = color.format_as(fmt);
    let hex = color.to_hex();

    if send_request(sock, &IpcRequest::RecordColor { hex: hex.clone() }).is_err() {
        let store = kopipe_store::Store::open_default()?;
        let _ = store.record_history(daemon::color_entry(hex));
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

pub(crate) fn handle_ocr(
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

    let text = fs::read(&img_path).map_err(Into::into).and_then(|image| {
        let language = UiLanguage::resolve(&KopipeConfig::load_or_default().ui.language);
        kopipe_platform::read_image_text(&image, &kopipe_platform::ocr_languages(language)?)
    });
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

pub(crate) fn handle_sync_cli(action: SyncAction, as_json: bool) -> Result<()> {
    let key_path = sync::default_sync_key_path();
    match action {
        SyncAction::Init {
            hub,
            relay_only,
            client,
            port,
            token,
            key,
            key_stdin,
            auto_copy,
        } => {
            let mut cfg = KopipeConfig::load()?;
            cfg.sync.enabled = true;
            if let Some(p) = port {
                cfg.sync.port = p;
            }
            if let Some(t) = token {
                cfg.sync.auth_token = t;
            }

            let provided_key = match (key_stdin, key) {
                (true, None) => Some(read_secret_stdin()?),
                (false, Some(k)) => Some(k),
                (false, None) => None,
                _ => anyhow::bail!("provide at most one of --key or --key-stdin"),
            };

            let mut exported_key: Option<String> = None;
            let mut key_id: Option<String> = None;
            let mut key_loc: Option<kopipe_store::KeyLocation> = None;

            if hub {
                cfg.sync.role = kopipe_core::SyncRole::Hub;
                cfg.sync.relay_only = relay_only;
                cfg.sync.bind = "tailscale".to_string();
                if !relay_only {
                    if let Some(raw_key) = provided_key {
                        let (cipher, loc) = kopipe_store::sync_crypto::import_sync_key(
                            cfg.privacy.vault_key_storage,
                            &key_path,
                            &raw_key,
                        )?;
                        key_id = Some(cipher.key_id().to_string());
                        key_loc = Some(loc);
                    } else {
                        let (exported, cipher, loc) = kopipe_store::sync_crypto::ensure_sync_key(
                            cfg.privacy.vault_key_storage,
                            &key_path,
                            false,
                        )?;
                        exported_key = Some(exported);
                        key_id = Some(cipher.key_id().to_string());
                        key_loc = Some(loc);
                    }
                }
            } else if let Some(hub_host) = client {
                cfg.sync.role = kopipe_core::SyncRole::Client;
                cfg.sync.relay_only = false;
                cfg.sync.hub = hub_host;
                cfg.sync.auto_copy_remote = auto_copy;
                if let Some(raw_key) = provided_key {
                    let (cipher, loc) = kopipe_store::sync_crypto::import_sync_key(
                        cfg.privacy.vault_key_storage,
                        &key_path,
                        &raw_key,
                    )?;
                    key_id = Some(cipher.key_id().to_string());
                    key_loc = Some(loc);
                } else {
                    let st = kopipe_store::sync_crypto::sync_key_status(
                        cfg.privacy.vault_key_storage,
                        &key_path,
                    );
                    key_id = st.fingerprint;
                    key_loc = Some(st.location);
                }
            }

            cfg.save()?;
            notify_config_reload(&default_socket_path());

            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "protocol_version": kopipe_core::SYNC_PROTOCOL_VERSION,
                        "e2ee": true,
                        "role": cfg.sync.role.as_str(),
                        "relay_only": cfg.sync.relay_only,
                        "hub": cfg.sync.hub,
                        "port": cfg.sync.port,
                        "bind": cfg.sync.bind,
                        "auto_copy_remote": cfg.sync.auto_copy_remote,
                        "key_id": key_id,
                        "key_location": key_loc.map(kopipe_store::KeyLocation::as_str),
                        "sync_key": exported_key,
                        "secrets_synced": false,
                    }))?
                );
            } else {
                println!("Configured kopipe Tailscale Sync v2 (E2EE):");
                println!("  role:             {}", cfg.sync.role.as_str());
                if cfg.sync.role == kopipe_core::SyncRole::Client {
                    println!("  hub:              {}", cfg.sync.hub);
                    println!("  auto_copy_remote: {}", cfg.sync.auto_copy_remote);
                    if let Some(id) = &key_id {
                        println!(
                            "  E2EE Sync Key:    configured (key_id={id}, location={})",
                            key_loc.map_or("unknown", kopipe_store::KeyLocation::as_str)
                        );
                    } else {
                        println!(
                            "  E2EE Sync Key:    NOT SET — import from your Hub or first client via `kopipe sync key import --stdin`"
                        );
                    }
                } else if cfg.sync.relay_only {
                    println!("  mode:             encrypted relay-only (cannot decrypt contents or images; holds NO Sync Key)");
                    println!("  bind:             {}:{}", cfg.sync.bind, cfg.sync.port);
                    println!("  next step:        generate a key on your first client with `kopipe sync key generate` and import it on other clients.");
                } else {
                    println!("  bind:             {}:{}", cfg.sync.bind, cfg.sync.port);
                    if let Some(id) = &key_id {
                        println!(
                            "  E2EE Sync Key:    key_id={id} (stored in {}, never in config.toml)",
                            key_loc.map_or("unknown", kopipe_store::KeyLocation::as_str)
                        );
                    }
                    if let Some(sk) = &exported_key {
                        println!("  Sync Key:         {sk}");
                        println!("  Client setup:     printf '%s' '<SYNC_KEY>' | kopipe sync init --client <THIS_HOST> --key-stdin");
                    }
                }
                println!("  secrets:          NEVER synced (local Vault only)");
                println!("Restart or run `kopipe daemon` to keep syncing in the background, or run `kopipe sync now --backfill`.");
            }
        }
        SyncAction::Key { action } => {
            let cfg = KopipeConfig::load()?;
            let policy = cfg.privacy.vault_key_storage;
            match action {
                SyncKeyAction::Status => {
                    let status = kopipe_store::sync_crypto::sync_key_status(policy, &key_path);
                    if as_json {
                        println!("{}", serde_json::to_string_pretty(&status)?);
                    } else {
                        println!("Sync E2EE Key (Protocol v2):");
                        println!("  policy:            {}", status.policy.as_str());
                        println!("  active location:   {}", status.location.as_str());
                        println!("  usable under policy: {}", status.usable);
                        if status.conflict {
                            println!(
                                "  WARNING:           CONFLICT — OS keyring and key file contain different keys"
                            );
                        }
                        println!(
                            "  OS keyring:        {} (has_key={})",
                            if status.keyring_available { "available" } else { "unavailable" },
                            status.keyring_has_key
                        );
                        println!(
                            "  key_id:            {}",
                            status.fingerprint.as_deref().unwrap_or("(not configured)")
                        );
                        println!("  fallback path:     {}", status.file_path.display());
                    }
                }
                SyncKeyAction::Export => {
                    let exported = kopipe_store::sync_crypto::export_sync_key(policy, &key_path)?;
                    let status = kopipe_store::sync_crypto::sync_key_status(policy, &key_path);
                    if as_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "key": exported,
                                "key_id": status.fingerprint,
                                "location": status.location.as_str(),
                            }))?
                        );
                    } else {
                        println!("{exported}");
                    }
                }
                SyncKeyAction::Import { stdin, value } => {
                    let raw = match (stdin, value) {
                        (true, None) => read_secret_stdin()?,
                        (false, Some(v)) => v,
                        _ => anyhow::bail!("provide exactly one of --stdin or --value"),
                    };
                    let (cipher, loc) =
                        kopipe_store::sync_crypto::import_sync_key(policy, &key_path, &raw)?;
                    notify_config_reload(&default_socket_path());
                    if as_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": true,
                                "key_id": cipher.key_id(),
                                "location": loc.as_str(),
                            }))?
                        );
                    } else {
                        println!(
                            "Imported Sync Key (key_id={}, location={})",
                            cipher.key_id(),
                            loc.as_str()
                        );
                    }
                }
                SyncKeyAction::Generate { force } => {
                    let existing = kopipe_store::sync_crypto::sync_key_status(policy, &key_path);
                    if existing.conflict {
                        anyhow::bail!(
                            "Sync Key conflict detected (OS keyring and {} hold different keys). Export/verify the intended key from another peer and run `kopipe sync key import --stdin` instead of regenerating.",
                            existing.file_path.display()
                        );
                    }
                    if (existing.location != kopipe_store::KeyLocation::NotInitialized
                        || existing.keyring_has_key)
                        && !force
                    {
                        anyhow::bail!(
                            "A Sync Key already exists (key_id={}). To add a machine, run `kopipe sync key export` here and `kopipe sync key import --stdin` there.\n\
                             To replace the key everywhere:\n\
                             1. Keep a copy of the current key: `kopipe sync key export`\n\
                             2. Generate the new key: `kopipe sync key generate --force`\n\
                             3. On a relay-only Hub, run `kopipe sync reset-relay`\n\
                             4. On every other machine that holds the key, run `kopipe sync key import --stdin`\n\
                             5. Run `kopipe sync now --backfill` on each client",
                            existing.fingerprint.as_deref().unwrap_or("unknown")
                        );
                    }
                    let (exported, cipher, loc) =
                        kopipe_store::sync_crypto::ensure_sync_key(policy, &key_path, true)?;
                    notify_config_reload(&default_socket_path());
                    if as_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": true,
                                "key": exported,
                                "key_id": cipher.key_id(),
                                "location": loc.as_str(),
                            }))?
                        );
                    } else {
                        println!("Generated new Sync Key (key_id={}, location={}):", cipher.key_id(), loc.as_str());
                        println!("{exported}");
                    }
                }
            }
        }
        SyncAction::Status => {
            let cfg = KopipeConfig::load()?;
            let ts = kopipe_platform::query_tailscale_status();
            let store = kopipe_store::Store::open_default()?;
            let pending = store.sync_pending_count()?;
            let total = store.sync_total_count()?;
            let host_seqs = store.sync_host_seqs()?;
            let synced_peers = store.list_sync_peers()?;
            let key_status =
                kopipe_store::sync_crypto::sync_key_status(cfg.privacy.vault_key_storage, &key_path);
            let hub_health = if cfg.sync.role == kopipe_core::SyncRole::Client
                && !cfg.sync.hub.trim().is_empty()
            {
                kopipe_platform::resolve_hub_endpoint(&cfg.sync.hub, cfg.sync.port, &ts)
                    .ok()
                    .and_then(|(h, p)| sync::probe_hub_health(&h, p))
            } else {
                None
            };
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "enabled": cfg.sync.enabled,
                        "protocol_version": kopipe_core::SYNC_PROTOCOL_VERSION,
                        "e2ee": true,
                        "role": cfg.sync.role.as_str(),
                        "relay_only": cfg.sync.relay_only,
                        "hub": cfg.sync.hub,
                        "port": cfg.sync.port,
                        "auto_copy_remote": cfg.sync.auto_copy_remote,
                        "sync_key": key_status,
                        "secrets_synced": false,
                        "host_id": store.host_id(),
                        "hostname": store.hostname(),
                        "pending_events": pending,
                        "total_events": total,
                        "known_hosts": host_seqs,
                        "synced_peers": synced_peers,
                        "tailscale": ts,
                        "hub_health": hub_health,
                    }))?
                );
            } else {
                println!(
                    "kopipe sync: {} | protocol={} (E2EE) | role={}{} | host={} ({})",
                    if cfg.sync.enabled { "ENABLED" } else { "DISABLED" },
                    kopipe_core::SYNC_PROTOCOL_VERSION,
                    cfg.sync.role.as_str(),
                    if cfg.sync.role == kopipe_core::SyncRole::Hub && cfg.sync.relay_only {
                        " [relay-only]"
                    } else {
                        ""
                    },
                    store.hostname(),
                    store.host_id()
                );
                if cfg.sync.role == kopipe_core::SyncRole::Hub && cfg.sync.relay_only {
                    println!("E2EE Key:    not required (encrypted relay-only Hub; cannot decrypt contents or images)");
                } else {
                    println!(
                        "E2EE Key:    {} (location={}, policy={})",
                        key_status.fingerprint.as_deref().unwrap_or("NOT CONFIGURED"),
                        key_status.location.as_str(),
                        key_status.policy.as_str(),
                    );
                }
                println!(
                    "Tailscale:   {} ({}){}",
                    if ts.online { "ONLINE" } else { "OFFLINE" },
                    ts.backend_state,
                    ts.self_ipv4()
                        .map(|ip| format!(" | ip={ip}"))
                        .unwrap_or_default()
                );
                if cfg.sync.role == kopipe_core::SyncRole::Client {
                    println!(
                        "Hub:         {} | reachable={}",
                        if cfg.sync.hub.is_empty() {
                            "(not set)"
                        } else {
                            &cfg.sync.hub
                        },
                        hub_health.is_some()
                    );
                } else {
                    println!("Hub bind:    {}:{}", cfg.sync.bind, cfg.sync.port);
                }
                println!(
                    "Events:      pending={} | total={} | hosts={} | secrets=excluded",
                    pending,
                    total,
                    host_seqs.len()
                );
                if !synced_peers.is_empty() {
                    println!("Synced peers:");
                    for peer in &synced_peers {
                        let role = if peer.role.is_empty() {
                            "peer"
                        } else {
                            peer.role.as_str()
                        };
                        println!(
                            "  - {} [{}] | last_synced_ms={} | total_events={}",
                            peer.hostname, role, peer.last_synced_at_ms, peer.total_events
                        );
                    }
                }
            }
        }
        SyncAction::Peers => {
            let cfg = KopipeConfig::load_or_default();
            let ts = kopipe_platform::query_tailscale_status();
            let mut rows = Vec::new();
            for peer in ts.self_node.iter().chain(ts.peers.iter()) {
                let ip = peer
                    .tailscale_ips
                    .iter()
                    .find(|ip| !ip.contains(':'))
                    .or_else(|| peer.tailscale_ips.first())
                    .cloned()
                    .unwrap_or_default();
                let hub_ok = if peer.online && !ip.is_empty() {
                    sync::probe_hub_health(&ip, cfg.sync.port).is_some()
                } else {
                    false
                };
                rows.push(json!({
                    "host_name": peer.host_name,
                    "dns_name": peer.dns_name,
                    "ip": ip,
                    "os": peer.os,
                    "online": peer.online,
                    "is_self": peer.is_self,
                    "kopipe_hub": hub_ok,
                }));
            }
            if as_json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else if !ts.available {
                println!("Tailscale is unavailable ({}). Local kopipe continues normally.", ts.backend_state);
            } else {
                for row in &rows {
                    let marker = if row["is_self"].as_bool().unwrap_or(false) {
                        " (self)"
                    } else {
                        ""
                    };
                    let state = if row["online"].as_bool().unwrap_or(false) {
                        "online"
                    } else {
                        "offline"
                    };
                    let hub = if row["kopipe_hub"].as_bool().unwrap_or(false) {
                        " [kopipe hub]"
                    } else {
                        ""
                    };
                    println!(
                        "{:<22} {:<16} {:<8} {:<8}{}{}",
                        row["host_name"].as_str().unwrap_or(""),
                        row["ip"].as_str().unwrap_or(""),
                        row["os"].as_str().unwrap_or(""),
                        state,
                        marker,
                        hub
                    );
                }
            }
        }
        SyncAction::Now { backfill } => {
            let cfg = KopipeConfig::load()?;
            let store = kopipe_store::Store::open_default()?;
            let backfilled = if backfill {
                store.backfill_sync_events(&cfg.privacy)?
            } else {
                0
            };
            if cfg.sync.role == kopipe_core::SyncRole::Hub {
                if as_json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "ok": true,
                            "role": "hub",
                            "backfilled": backfilled,
                            "total_events": store.sync_total_count()?,
                        }))?
                    );
                } else {
                    println!(
                        "Hub local store ready (backfilled={backfilled}, total_events={}).",
                        store.sync_total_count()?
                    );
                }
                return Ok(());
            }
            let ts = kopipe_platform::query_tailscale_status();
            let report = sync::sync_once_with_hub(&store, &cfg.sync, &cfg.privacy, &ts)?;
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "hub": report.hub,
                        "backfilled": backfilled,
                        "pushed_events": report.pushed_events,
                        "pushed_blobs": report.pushed_blobs,
                        "pulled_events": report.pulled_events,
                        "pulled_blobs": report.pulled_blobs,
                        "rejected_events": report.rejected_events,
                        "deferred_events": report.deferred_events,
                        "skipped_oversized_events": report.skipped_oversized_events,
                    }))?
                );
            } else {
                println!(
                    "Synced with {} (backfilled={}, pushed={} events / {} blobs, pulled={} events / {} blobs)",
                    report.hub,
                    backfilled,
                    report.pushed_events,
                    report.pushed_blobs,
                    report.pulled_events,
                    report.pulled_blobs
                );
                if report.rejected_events > 0 {
                    eprintln!(
                        "Note: {} local event(s) were rejected by Hub policy and remain unsynced.",
                        report.rejected_events
                    );
                }
                if report.deferred_events > 0 {
                    eprintln!(
                        "Note: {} local event(s) were deferred (blob upload rejected/failed) and will retry.",
                        report.deferred_events
                    );
                }
                if report.skipped_oversized_events > 0 {
                    eprintln!(
                        "Note: {} remote image event(s) exceeded local sync.max_blob_bytes and were skipped.",
                        report.skipped_oversized_events
                    );
                }
            }
        }
        SyncAction::ResetRelay => {
            anyhow::ensure!(
                KopipeConfig::load()?.sync.relay_only,
                "this machine is not a relay-only Hub (sync.relay_only is off)"
            );
            let removed = kopipe_store::Store::open_default()?.reset_relay()?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&json!({ "ok": true, "removed_events": removed }))?);
            } else {
                println!("Dropped {removed} relayed event(s) and all relayed images.");
            }
        }
        SyncAction::Serve {
            bind,
            port,
            token,
            relay_only,
        } => {
            let mut cfg = KopipeConfig::load()?;
            cfg.sync.enabled = true;
            cfg.sync.role = kopipe_core::SyncRole::Hub;
            if relay_only {
                cfg.sync.relay_only = true;
            }
            if let Some(b) = bind {
                cfg.sync.bind = b;
            }
            if let Some(p) = port {
                cfg.sync.port = p;
            }
            if let Some(t) = token {
                cfg.sync.auth_token = t;
            }
            let store = std::sync::Arc::new(std::sync::Mutex::new(
                kopipe_store::Store::open_default()?,
            ));
            sync::run_sync_hub(
                store,
                cfg,
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            )?;
        }
    }
    Ok(())
}

