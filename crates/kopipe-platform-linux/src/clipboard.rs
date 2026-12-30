use crate::hyprland::HyprlandBackend;
use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardOffer, ClipboardPayload, ContentKind, KopipeConfig, NewHistoryEntry,
    MAX_HTML_CONTENT_BYTES, PasswordManagerPolicy, WindowContextBackend, classify_text, html_from_clipboard,
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::process::{Command, Stdio};
use std::sync::{Arc, RwLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
};

#[derive(Debug, Default, Clone)]
pub struct WaylandClipboardBackend;

impl ClipboardBackend for WaylandClipboardBackend {
    fn set_content(&self, payload: &ClipboardPayload) -> Result<()> {
        let Some((mime, bytes)) = pick_primary_write_entry(payload) else {
            return Ok(());
        };
        let mut child = Command::new("wl-copy")
            .args(["--type", mime])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("spawn wl-copy")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(bytes)?;
        }
        let status = child.wait().context("wait for wl-copy")?;
        if !status.success() {
            anyhow::bail!("wl-copy exited with status {status}");
        }
        Ok(())
    }
}

fn pick_primary_write_entry(payload: &ClipboardPayload) -> Option<(&str, &[u8])> {
    const PRIORITY: &[&str] = &[
        "image/png",
        "image/jpeg",
        "image/webp",
        "text/uri-list",
        // shortcut: wl-copy also serves this markup to apps that ask for plain text.
        // Own the selection here when both formats matter in one paste.
        "text/html",
        "text/plain;charset=utf-8",
        "text/plain",
    ];
    for mime in PRIORITY {
        if let Some(bytes) = payload.entries.get(*mime) {
            return Some((*mime, bytes.as_slice()));
        }
    }
    payload
        .entries
        .iter()
        .next()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetMime {
    FileUriList,
    Image(&'static str),
    Text(&'static str),
}

fn select_mime_to_read(mimes: &[String]) -> Option<TargetMime> {
    if mimes.iter().any(|m| m == "text/uri-list") {
        return Some(TargetMime::FileUriList);
    }
    for img_mime in ["image/png", "image/jpeg", "image/webp"] {
        if mimes.iter().any(|m| m == img_mime) {
            return Some(TargetMime::Image(img_mime));
        }
    }
    for text_mime in ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"] {
        if mimes.iter().any(|m| m == text_mime) {
            return Some(TargetMime::Text(text_mime));
        }
    }
    None
}

fn offers_html(config: &KopipeConfig, target: TargetMime, mimes: &[String]) -> bool {
    config.features.rich_text
        && matches!(target, TargetMime::Text(_))
        && mimes.iter().any(|mime| mime == "text/html")
}

enum ActiveOffer {
    Ext(ExtDataControlOfferV1),
    Wlr(ZwlrDataControlOfferV1),
}

impl ActiveOffer {
    fn receive(&self, mime: String, fd: std::os::fd::BorrowedFd<'_>) {
        match self {
            Self::Ext(o) => o.receive(mime, fd),
            Self::Wlr(o) => o.receive(mime, fd),
        }
    }

    fn destroy(self) {
        match self {
            Self::Ext(o) => o.destroy(),
            Self::Wlr(o) => o.destroy(),
        }
    }
}

struct WatcherState {
    seat: Option<wl_seat::WlSeat>,
    ext_manager: Option<ExtDataControlManagerV1>,
    wlr_manager: Option<ZwlrDataControlManagerV1>,
    ext_device: Option<ExtDataControlDeviceV1>,
    wlr_device: Option<ZwlrDataControlDeviceV1>,
    offer_mimes: HashMap<u32, Vec<String>>,
    pending_selection: Option<(ActiveOffer, Vec<String>)>,
}

impl WatcherState {
    fn new() -> Self {
        Self {
            seat: None,
            ext_manager: None,
            wlr_manager: None,
            ext_device: None,
            wlr_device: None,
            offer_mimes: HashMap::new(),
            pending_selection: None,
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for WatcherState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind::<wl_seat::WlSeat, _, _>(
                        name,
                        version.min(1),
                        qh,
                        (),
                    ));
                }
                "ext_data_control_manager_v1" if state.ext_manager.is_none() => {
                    state.ext_manager =
                        Some(registry.bind::<ExtDataControlManagerV1, _, _>(name, 1, qh, ()));
                }
                "zwlr_data_control_manager_v1" if state.wlr_manager.is_none() => {
                    state.wlr_manager =
                        Some(registry.bind::<ZwlrDataControlManagerV1, _, _>(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for WatcherState {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for WatcherState {
    fn event(
        _: &mut Self,
        _: &ExtDataControlManagerV1,
        _: <ExtDataControlManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for WatcherState {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlManagerV1,
        _: <ZwlrDataControlManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtDataControlOfferV1, ()> for WatcherState {
    fn event(
        state: &mut Self,
        offer: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            state
                .offer_mimes
                .entry(offer.id().protocol_id())
                .or_default()
                .push(mime_type);
        }
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for WatcherState {
    fn event(
        state: &mut Self,
        offer: &ZwlrDataControlOfferV1,
        event: zwlr_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event {
            state
                .offer_mimes
                .entry(offer.id().protocol_id())
                .or_default()
                .push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for WatcherState {
    fn event(
        state: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::Finished => state.ext_device = None,
            ext_data_control_device_v1::Event::DataOffer { id } => {
                state.offer_mimes.entry(id.id().protocol_id()).or_default();
            }
            ext_data_control_device_v1::Event::Selection { id } => {
                if let Some(offer) = id {
                    let mimes = state
                        .offer_mimes
                        .remove(&offer.id().protocol_id())
                        .unwrap_or_default();
                    if let Some((old, _)) = state
                        .pending_selection
                        .replace((ActiveOffer::Ext(offer), mimes))
                    {
                        old.destroy();
                    }
                } else if let Some((old, _)) = state.pending_selection.take() {
                    old.destroy();
                }
            }
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                state.offer_mimes.remove(&offer.id().protocol_id());
                offer.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(WatcherState, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for WatcherState {
    fn event(
        state: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_device_v1::Event::Finished => state.wlr_device = None,
            zwlr_data_control_device_v1::Event::DataOffer { id } => {
                state.offer_mimes.entry(id.id().protocol_id()).or_default();
            }
            zwlr_data_control_device_v1::Event::Selection { id } => {
                if let Some(offer) = id {
                    let mimes = state
                        .offer_mimes
                        .remove(&offer.id().protocol_id())
                        .unwrap_or_default();
                    if let Some((old, _)) = state
                        .pending_selection
                        .replace((ActiveOffer::Wlr(offer), mimes))
                    {
                        old.destroy();
                    }
                } else if let Some((old, _)) = state.pending_selection.take() {
                    old.destroy();
                }
            }
            zwlr_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                state.offer_mimes.remove(&offer.id().protocol_id());
                offer.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(WatcherState, ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

#[derive(Debug)]
pub struct MissingDataControl;

impl std::fmt::Display for MissingDataControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Wayland compositor supports neither ext-data-control-v1 nor zwlr-data-control-v1")
    }
}

impl std::error::Error for MissingDataControl {}

/// Runs a blocking Wayland clipboard watcher loop using `ext-data-control-v1` (preferred)
/// or `zwlr-data-control-v1`, sending sanitized `NewHistoryEntry` records over `tx`.
pub fn run_wayland_clipboard_watcher(
    config: Arc<RwLock<KopipeConfig>>,
    paused: Arc<AtomicBool>,
    tx: Sender<NewHistoryEntry>,
) -> Result<()> {
    let conn = Connection::connect_to_env().context("connect to Wayland display")?;
    let display = conn.display();
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let mut state = WatcherState::new();

    display.get_registry(&qh, ());
    queue.roundtrip(&mut state).context("wayland initial roundtrip")?;

    let seat = state
        .seat
        .clone()
        .context("Wayland compositor did not advertise wl_seat")?;

    if let Some(ext_mgr) = state.ext_manager.as_ref() {
        tracing::info!("clipboard watcher bound ext-data-control-v1");
        state.ext_device = Some(ext_mgr.get_data_device(&seat, &qh, ()));
    } else if let Some(wlr_mgr) = state.wlr_manager.as_ref() {
        tracing::info!("clipboard watcher bound zwlr-data-control-v1");
        state.wlr_device = Some(wlr_mgr.get_data_device(&seat, &qh, ()));
    } else {
        anyhow::bail!(MissingDataControl);
    }

    queue
        .roundtrip(&mut state)
        .context("wayland data device roundtrip")?;
    // Drop the initial pre-existing selection on startup if needed? Actually capturing it or ignoring is fine;
    // keep it if non-empty, handled uniformly below.
    loop {
        anyhow::ensure!(
            state.ext_device.is_some() || state.wlr_device.is_some(),
            "Wayland clipboard device stopped"
        );
        if let Some((offer, mimes)) = state.pending_selection.take() {
            let current_cfg = config.read().map(|g| g.clone()).unwrap_or_default();
            let hypr = HyprlandBackend::new(current_cfg.clone());
            if let Err(err) = handle_selection_offer(
                &conn,
                offer,
                mimes,
                &current_cfg,
                &hypr,
                &paused,
                &tx,
            ) {
                tracing::warn!("failed handling clipboard offer: {err}");
            }
        }
        queue
            .blocking_dispatch(&mut state)
            .context("wayland dispatch error")?;
    }
}

fn handle_selection_offer(
    conn: &Connection,
    offer: ActiveOffer,
    mimes: Vec<String>,
    config: &KopipeConfig,
    hypr: &HyprlandBackend,
    paused: &Arc<AtomicBool>,
    tx: &Sender<NewHistoryEntry>,
) -> Result<()> {
    if paused.load(Ordering::Relaxed) {
        offer.destroy();
        return Ok(());
    }

    let source = hypr.active_window().ok().flatten();
    let offer_meta = ClipboardOffer {
        mime_types: mimes.clone(),
        source: source.clone(),
        observed_at_ms: 0,
    };

    // Privacy gate 1: password manager hint MIME -> skip BEFORE reading any bytes (unless Quarantine)!
    if offer_meta.is_sensitive_hint()
        && config.privacy.password_manager_policy == PasswordManagerPolicy::Skip
    {
        tracing::debug!("skipped sensitive clipboard offer (password manager hint)");
        offer.destroy();
        return Ok(());
    }

    // Privacy gate 2: excluded app class -> skip BEFORE reading any bytes (unless Quarantine)!
    if let Some(src) = &source
        && config.is_app_excluded(&src.app_class)
        && config.privacy.password_manager_policy == PasswordManagerPolicy::Skip
    {
        tracing::debug!("skipped clipboard offer from excluded app: {}", src.app_class);
        offer.destroy();
        return Ok(());
    }

    let Some(target) = select_mime_to_read(&mimes) else {
        offer.destroy();
        return Ok(());
    };

    let target_mime_str = match target {
        TargetMime::FileUriList => "text/uri-list",
        TargetMime::Image(m) | TargetMime::Text(m) => m,
    };

    let receive = |mime: &str, max_bytes: usize| -> Result<Vec<u8>> {
        let (mut reader, writer) = std::io::pipe().context("create receive pipe")?;
        offer.receive(mime.to_string(), writer.as_fd());
        drop(writer);
        conn.flush().context("flush wayland receive request")?;
        read_pipe_with_timeout(&mut reader, max_bytes + 1, Duration::from_secs(2))
    };
    let max_bytes = config.history.max_blob_bytes;
    let bytes = receive(target_mime_str, max_bytes);
    // Keep the text even when its HTML cannot be read.
    let html = (bytes.is_ok() && offers_html(config, target, &mimes))
        .then(|| receive("text/html", MAX_HTML_CONTENT_BYTES).ok())
        .flatten()
        .and_then(html_from_clipboard);
    offer.destroy();
    let bytes = bytes?;

    if bytes.is_empty() || bytes.len() > max_bytes {
        return Ok(());
    }

    let entry = build_history_entry(target, target_mime_str, mimes, bytes, source);
    if let Some(entry) = entry {
        let _ = tx.send(NewHistoryEntry { html_content: html, ..entry });
    }
    Ok(())
}

fn read_pipe_with_timeout(
    reader: &mut std::io::PipeReader,
    limit: usize,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let fd = reader.as_raw_fd();
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];

    while out.len() < limit {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            anyhow::bail!("timed out reading Wayland clipboard offer");
        };
        let timeout_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err.into());
        }
        if rc == 0 {
            anyhow::bail!("timed out reading Wayland clipboard offer");
        }
        let max_read = buf.len().min(limit - out.len());
        match reader.read(&mut buf[..max_read]) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.into()),
        }
    }
    Ok(out)
}

fn build_history_entry(
    target: TargetMime,
    selected_mime: &str,
    all_mimes: Vec<String>,
    bytes: Vec<u8>,
    source: Option<kopipe_core::WindowContext>,
) -> Option<NewHistoryEntry> {
    let byte_size = bytes.len() as u64;
    match target {
        TargetMime::FileUriList => {
            let text = String::from_utf8(bytes).ok()?;
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            let hash = blake3::hash(trimmed.as_bytes()).to_hex().to_string();
            Some(NewHistoryEntry {
                source,
                kind: ContentKind::File,
                mime_types: all_mimes,
                text_content: Some(trimmed.to_string()),
                html_content: None,
                blob_bytes: None,
                image_width: None,
                image_height: None,
                content_hash: hash,
                byte_size,
            })
        }
        TargetMime::Image(_) => {
            let (width, height) = imagesize::blob_size(&bytes)
                .map(|sz| (Some(sz.width as u32), Some(sz.height as u32)))
                .unwrap_or((None, None));
            let hash = blake3::hash(&bytes).to_hex().to_string();
            let label = match (width, height) {
                (Some(w), Some(h)) => format!("Image {w}x{h} ({selected_mime})"),
                _ => format!("Image ({selected_mime})"),
            };
            Some(NewHistoryEntry {
                source,
                kind: ContentKind::Image,
                mime_types: all_mimes,
                text_content: Some(label),
                html_content: None,
                blob_bytes: Some(bytes),
                image_width: width,
                image_height: height,
                content_hash: hash,
                byte_size,
            })
        }
        TargetMime::Text(_) => {
            let text = String::from_utf8(bytes).ok()?;
            if text.trim().is_empty() {
                return None;
            }
            let kind = classify_text(&text);
            let hash = kopipe_core::history_text_hash(&text);
            Some(NewHistoryEntry {
                source,
                kind,
                mime_types: all_mimes,
                text_content: Some(text),
                html_content: None,
                blob_bytes: None,
                image_width: None,
                image_height: None,
                content_hash: hash,
                byte_size,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_mime_priority_correctly() {
        assert_eq!(
            select_mime_to_read(&["text/plain".into(), "image/png".into()]),
            Some(TargetMime::Image("image/png"))
        );
        assert_eq!(
            select_mime_to_read(&["text/plain".into(), "text/uri-list".into()]),
            Some(TargetMime::FileUriList)
        );
        assert_eq!(
            select_mime_to_read(&["text/plain;charset=utf-8".into()]),
            Some(TargetMime::Text("text/plain;charset=utf-8"))
        );
    }

    #[test]
    fn reads_html_only_next_to_text_and_when_turned_on() {
        let mut config = KopipeConfig::default();
        let mimes = ["text/html".to_string(), "text/plain".to_string()];
        let text = TargetMime::Text("text/plain");
        assert!(!offers_html(&config, text, &mimes));
        config.features.rich_text = true;
        assert!(offers_html(&config, text, &mimes));
        assert!(!offers_html(&config, text, &mimes[1..]));
        assert!(!offers_html(&config, TargetMime::Image("image/png"), &mimes));
        assert!(!offers_html(&config, TargetMime::FileUriList, &mimes));
    }

    #[test]
    fn rich_payloads_are_written_as_html_and_text_stays_plain() {
        let mut payload = ClipboardPayload::text("a");
        assert_eq!(pick_primary_write_entry(&payload), Some(("text/plain;charset=utf-8", &b"a"[..])));
        payload.entries.insert("text/html".into(), b"<b>a</b>".to_vec());
        assert_eq!(pick_primary_write_entry(&payload), Some(("text/html", &b"<b>a</b>"[..])));
    }

    #[test]
    fn builds_text_history_entry_with_classification() {
        let entry = build_history_entry(
            TargetMime::Text("text/plain;charset=utf-8"),
            "text/plain;charset=utf-8",
            vec!["text/plain;charset=utf-8".into()],
            b"https://atuin.sh/".to_vec(),
            None,
        )
        .expect("entry");
        assert_eq!(entry.kind, ContentKind::Url);
        assert_eq!(entry.text_content.as_deref(), Some("https://atuin.sh/"));
    }
}
