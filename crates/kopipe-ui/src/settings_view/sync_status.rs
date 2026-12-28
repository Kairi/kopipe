use crate::{KopipeWindow, chrome, hex_alpha, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{
    SyncPeerRecord, SyncRole, TailscalePeer, TailscaleStatus, ThemePalette, UiLanguage,
};
use std::collections::HashSet;

#[derive(Clone, Copy)]
struct SyncStatusTheme<'a> {
    palette: &'a ThemePalette,
    inner: Rgba,
    green: u32,
    amber: u32,
    hub_purple: u32,
}

impl<'a> SyncStatusTheme<'a> {
    fn new(palette: &'a ThemePalette, inner: Rgba) -> Self {
        let light = palette.is_light();
        Self {
            palette,
            inner,
            green: if light { 0x15803D } else { 0x4ADE80 },
            amber: if light { 0xB45309 } else { 0xFBBF24 },
            hub_purple: if light { 0x6D28D9 } else { 0xC084FC },
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn peer_ipv4(peer: &TailscalePeer) -> &str {
    peer.tailscale_ips
        .iter()
        .find(|ip| !ip.contains(':'))
        .or_else(|| peer.tailscale_ips.first())
        .map(String::as_str)
        .unwrap_or("")
}

fn strip_optional_port(target: &str) -> &str {
    let trimmed = target.trim();
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((host, _)) = rest.split_once(']')
    {
        return host;
    }
    if trimmed.matches(':').count() == 1
        && let Some((host, port)) = trimmed.split_once(':')
        && port.chars().all(|c| c.is_ascii_digit())
    {
        return host;
    }
    trimmed
}

fn normalize_host(name: &str) -> String {
    let lower = name.trim().trim_end_matches('.').to_ascii_lowercase();
    lower.strip_suffix(".local").unwrap_or(&lower).to_string()
}

pub(crate) fn peer_matches_hub(peer: &TailscalePeer, configured_hub: &str) -> bool {
    let needle = strip_optional_port(configured_hub)
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    let host = peer.host_name.trim().to_ascii_lowercase();
    let dns = peer
        .dns_name
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let short_dns = dns.split('.').next().unwrap_or("");
    host == needle
        || dns == needle
        || short_dns == needle
        || peer
            .tailscale_ips
            .iter()
            .any(|ip| ip.eq_ignore_ascii_case(&needle))
}

fn status_badge(label: impl Into<SharedString>, color: u32, with_dot: bool) -> Div {
    div()
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_md()
        .bg(hex_alpha(color, 0.14))
        .border_1()
        .border_color(hex_alpha(color, 0.42))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .when(with_dot, |el| {
            el.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rgb(color)))
        })
        .child(label.into())
}

fn small_tag(label: &'static str, color: u32) -> Div {
    div()
        .flex_shrink_0()
        .px_1p5()
        .py(px(1.0))
        .rounded_sm()
        .bg(hex_alpha(color, 0.14))
        .border_1()
        .border_color(hex_alpha(color, 0.35))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(color))
        .child(label)
}

fn format_event_count(lang: UiLanguage, count: u64) -> String {
    match lang {
        UiLanguage::En if count == 1 => "1 event".into(),
        UiLanguage::En => format!("{count} events"),
        UiLanguage::Ja => format!("{count} 件"),
        UiLanguage::Zh => format!("{count} 条"),
        UiLanguage::Ko => format!("{count}건"),
    }
}

fn sorted_tailscale_machines<'a>(
    ts: &'a TailscaleStatus,
    configured_hub: &str,
) -> Vec<&'a TailscalePeer> {
    let mut nodes: Vec<&'a TailscalePeer> = ts.self_node.iter().chain(ts.peers.iter()).collect();
    nodes.sort_by(|a, b| {
        let rank = |p: &TailscalePeer| -> u8 {
            if p.is_self {
                0
            } else if peer_matches_hub(p, configured_hub) {
                1
            } else if p.online {
                2
            } else {
                3
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| {
            a.host_name
                .to_ascii_lowercase()
                .cmp(&b.host_name.to_ascii_lowercase())
        })
    });
    nodes
}

impl KopipeWindow {
    pub(super) fn render_sync_status_dashboard(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let surf = self.surface_alpha();
        let theme = SyncStatusTheme::new(palette, self.inner_alpha());
        let t = self.l10n();

        let active = &self.app.config.sync;
        let draft_differs = self.settings_draft.sync != *active;
        let snapshot = self.sync_dashboard.as_ref();

        let (role_label, role_color) = match active.role {
            SyncRole::Hub => (
                t.pick("Hub", "Hub (ハブ)", "Hub (中心)", "Hub (허브)"),
                theme.hub_purple,
            ),
            SyncRole::Client => (
                t.pick(
                    "Client",
                    "Client (クライアント)",
                    "Client (客户端)",
                    "Client (클라이언트)",
                ),
                palette.accent,
            ),
        };
        let (state_label, state_color) = if active.enabled {
            (t.pick("Active", "有効", "已启用", "활성"), theme.green)
        } else {
            (
                t.pick("Disabled", "無効", "已停用", "비활성"),
                palette.muted,
            )
        };

        let local_host = snapshot
            .map(|s| s.local_hostname.as_str())
            .filter(|h| !h.is_empty())
            .unwrap_or(self.app.hostname.as_str());
        let self_ip = snapshot.and_then(|s| s.tailscale.self_ipv4());
        let host_with_ip = match self_ip {
            Some(ip) if !ip.is_empty() => format!("{local_host} ({ip})"),
            _ => local_host.to_string(),
        };

        let endpoint_line = match active.role {
            SyncRole::Client => {
                let hub_target = if active.hub.trim().is_empty() {
                    t.pick("(not set)", "（未設定）", "（未设置）", "(미설정)")
                        .to_string()
                } else {
                    format!("{}:{}", active.hub.trim(), active.port)
                };
                match t.0 {
                    UiLanguage::En => format!("Target Hub: {hub_target}"),
                    UiLanguage::Ja => format!("接続先 Hub: {hub_target}"),
                    UiLanguage::Zh => format!("目标 Hub: {hub_target}"),
                    UiLanguage::Ko => format!("대상 Hub: {hub_target}"),
                }
            }
            SyncRole::Hub => {
                let bind = format!("{}:{}", active.bind.trim(), active.port);
                match t.0 {
                    UiLanguage::En => format!("Listening on: {bind}"),
                    UiLanguage::Ja => format!("待受アドレス: {bind}"),
                    UiLanguage::Zh => format!("监听地址: {bind}"),
                    UiLanguage::Ko => format!("수신 주소: {bind}"),
                }
            }
        };

        let metrics_line = match snapshot {
            Some(s) => match t.0 {
                UiLanguage::En => format!(
                    "Pending: {} · Log events: {}",
                    s.pending_local_events, s.total_sync_events
                ),
                UiLanguage::Ja => format!(
                    "未送信: {} 件 · ログ: {} 件",
                    s.pending_local_events, s.total_sync_events
                ),
                UiLanguage::Zh => format!(
                    "待发送: {} 条 · 日志: {} 条",
                    s.pending_local_events, s.total_sync_events
                ),
                UiLanguage::Ko => format!(
                    "대기 중: {}건 · 로그: {}건",
                    s.pending_local_events, s.total_sync_events
                ),
            },
            None => t
                .pick(
                    "Loading status…",
                    "状態を読み込み中…",
                    "正在加载状态…",
                    "상태 불러오는 중…",
                )
                .to_string(),
        };

        let refresh_label = if self.sync_dashboard_loading {
            t.pick("Refreshing…", "更新中…", "刷新中…", "새로고침 중…")
        } else {
            t.pick("Refresh", "再読込", "刷新", "새로고침")
        };

        let now = snapshot
            .map(|s| s.refreshed_at_ms.max(now_ms()))
            .unwrap_or_else(now_ms);
        let synced_peers: &[SyncPeerRecord] = snapshot
            .map(|s| s.synced_peers.as_slice())
            .unwrap_or(&[]);
        let synced_names: HashSet<String> = synced_peers
            .iter()
            .map(|p| normalize_host(&p.hostname))
            .collect();

        let is_relay_hub = active.role == SyncRole::Hub && active.relay_only;
        let (e2ee_line, e2ee_color) = if is_relay_hub {
            (
                t.pick(
                    "E2EE v2 · Zero-Knowledge Relay (holds no Sync Key)",
                    "E2EE v2 · ゼロ知識リレー専用（Sync Key 非保持）",
                    "E2EE v2 · 零知识纯中继（不持有同步密钥）",
                    "E2EE v2 · 제로지식 릴레이 전용 (동기화 키 미보유)",
                )
                .to_string(),
                theme.hub_purple,
            )
        } else if let Some(s) = snapshot {
            match s.sync_key_status.fingerprint.as_deref() {
                Some(key_id) => {
                    let loc = match s.sync_key_status.location {
                        kopipe_store::KeyLocation::OsKeyring => {
                            t.pick("OS Keyring", "OS キーリング", "系统钥匙串", "OS 키링")
                        }
                        kopipe_store::KeyLocation::File => {
                            t.pick("File 0600", "ファイル 0600", "文件 0600", "파일 0600")
                        }
                        kopipe_store::KeyLocation::NotInitialized => "-",
                    };
                    (format!("E2EE v2 · key {key_id} ({loc})"), theme.green)
                }
                None => (
                    t.pick(
                        "E2EE v2 · Sync Key missing — run `kopipe sync init` or `kopipe sync key import`",
                        "E2EE v2 · Sync Key 未設定 — `kopipe sync init` または `kopipe sync key import` を実行",
                        "E2EE v2 · 未配置同步密钥 — 请运行 `kopipe sync init` 或 `kopipe sync key import`",
                        "E2EE v2 · 동기화 키 미설정 — `kopipe sync init` 또는 `kopipe sync key import` 실행",
                    )
                    .to_string(),
                    theme.amber,
                ),
            }
        } else {
            ("E2EE v2".to_string(), palette.muted)
        };

        let synced_section = self.render_synced_peers_block(synced_peers, now, theme);
        let tailscale_section = self.render_tailscale_peers_block(
            snapshot.map(|s| &s.tailscale),
            &active.hub,
            active.role == SyncRole::Client,
            &synced_names,
            theme,
        );

        div()
            .id("sync-status-dashboard")
            .test_support()
            .flex_shrink_0()
            .v_flex()
            .gap_2p5()
            .p_3()
            .rounded_lg()
            .bg(surf)
            .border_1()
            .border_color(rgb(palette.border))
            // Header: title + active role + active state + actions
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .flex_wrap()
                            .gap_1p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.accent))
                                    .child(icons::icon_glyph(icons::SYNC, rgb(palette.accent)))
                                    .child(t.pick(
                                        "SYNC STATUS",
                                        "同期ステータス",
                                        "同步状态",
                                        "동기화 상태",
                                    )),
                            )
                            .child(status_badge(role_label, role_color, false))
                            .when(is_relay_hub, |el| {
                                el.child(small_tag(
                                    t.pick("Relay-Only", "リレー専用", "纯中继", "릴레이 전용"),
                                    theme.hub_purple,
                                ))
                            })
                            .child(small_tag("E2EE v2", theme.green))
                            .child(status_badge(state_label, state_color, true))
                            .when(draft_differs, |el| {
                                el.child(small_tag(
                                    t.pick("Unsaved", "未保存", "未保存", "미저장"),
                                    theme.amber,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .when(active.role == SyncRole::Client, |el| {
                                el.child(
                                    chrome::button(
                                        "sync-dashboard-now-btn",
                                        icons::SYNC,
                                        t.pick(
                                            "Sync Now",
                                            "今すぐ同期",
                                            "立即同步",
                                            "지금 동기화",
                                        ),
                                        None,
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .text_xs()
                                    .test_support()
                                    .when(!active.enabled, |btn| btn.opacity(0.65))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_sync_now_action(cx);
                                    })),
                                )
                            })
                            .child(
                                chrome::button(
                                    "sync-dashboard-refresh-btn",
                                    icons::RESTORE,
                                    refresh_label,
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .text_xs()
                                .test_support()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_sync_dashboard(cx);
                                })),
                            ),
                    ),
            )
            // 1. This machine & Role summary
            .child(
                div()
                    .id("sync-dashboard-self")
                    .test_support()
                    .v_flex()
                    .gap_1()
                    .px_2p5()
                    .py_2()
                    .rounded_md()
                    .bg(theme.inner)
                    .border_1()
                    .border_color(hex_alpha(palette.border, 0.7))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .min_w_0()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(rgb(palette.muted))
                                            .child(t.pick(
                                                "This machine:",
                                                "このマシン:",
                                                "本机:",
                                                "이 기기:",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.foreground))
                                            .truncate()
                                            .child(host_with_ip),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(metrics_line),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(rgb(palette.muted))
                                    .truncate()
                                    .child(endpoint_line),
                            )
                            .when(!active.enabled, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(rgb(theme.amber))
                                        .child(t.pick(
                                            "Enable Tailscale Sync below & press Ctrl+S",
                                            "下の「Tailscale 同期」をオンにして Ctrl+S で保存",
                                            "请在下方开启 Tailscale 同步并按 Ctrl+S 保存",
                                            "아래에서 Tailscale 동기화를 켜고 Ctrl+S로 저장",
                                        )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("sync-dashboard-e2ee")
                            .test_support()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(e2ee_color))
                            .truncate()
                            .child(e2ee_line),
                    ),
            )
            // 2. Synced machines & last sync time
            .child(synced_section)
            // 3. Visible Tailscale machines
            .child(tailscale_section)
            .into_any_element()
    }

    fn render_synced_peers_block(
        &self,
        peers: &[SyncPeerRecord],
        now: i64,
        theme: SyncStatusTheme<'_>,
    ) -> AnyElement {
        let palette = theme.palette;
        let t = self.l10n();
        let header = match t.0 {
            UiLanguage::En => format!("SYNCED MACHINES ({})", peers.len()),
            UiLanguage::Ja => format!("同期済みマシン ({})", peers.len()),
            UiLanguage::Zh => format!("已同步设备 ({})", peers.len()),
            UiLanguage::Ko => format!("동기화된 기기 ({})", peers.len()),
        };

        div()
            .id("sync-synced-peers")
            .test_support()
            .v_flex()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.muted))
                    .child(header),
            )
            .when(peers.is_empty(), |el| {
                let empty_text = if self.sync_dashboard.is_none() && self.sync_dashboard_loading {
                    t.loading_label()
                } else {
                    t.pick(
                        "No machines have synced yet. Click Sync Now or wait for the next sync cycle.",
                        "まだ同期履歴がありません。「今すぐ同期」を実行するか、他マシンとの同期完了後に表示されます。",
                        "尚无同步记录。请点击「立即同步」或等待设备完成一次同步。",
                        "아직 동기화 기록이 없습니다. '지금 동기화'를 누르거나 다른 기기와 동기화된 후 표시됩니다.",
                    )
                };
                el.child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(theme.inner)
                        .border_1()
                        .border_color(hex_alpha(palette.border, 0.5))
                        .text_xs()
                        .text_color(rgb(palette.muted))
                        .child(empty_text),
                )
            })
            .when(!peers.is_empty(), |el| {
                el.child(
                    div()
                        .v_flex()
                        .gap_1()
                        .children(peers.iter().enumerate().map(|(idx, peer)| {
                            let role_tag = match peer.role.as_str() {
                                "hub" => Some(("Hub", theme.hub_purple)),
                                "relay" => Some(("Relay", theme.hub_purple)),
                                "client" => Some(("Client", palette.accent)),
                                _ => None,
                            };
                            let rel_time = t.relative_time(now, peer.last_synced_at_ms);
                            div()
                                .id(("sync-peer-row", idx))
                                .test_support()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(theme.inner)
                                .border_1()
                                .border_color(hex_alpha(palette.border, 0.6))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .w(px(7.0))
                                                .h(px(7.0))
                                                .rounded_full()
                                                .bg(rgb(theme.green)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(palette.foreground))
                                                .truncate()
                                                .child(peer.hostname.clone()),
                                        )
                                        .when_some(role_tag, |row, (label, color)| {
                                            row.child(small_tag(label, color))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .text_xs()
                                        .when(peer.total_events > 0, |row| {
                                            row.child(
                                                div()
                                                    .text_color(rgb(palette.muted))
                                                    .child(format_event_count(
                                                        t.0,
                                                        peer.total_events,
                                                    )),
                                            )
                                        })
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(palette.accent))
                                                .child(rel_time),
                                        ),
                                )
                        })),
                )
            })
            .into_any_element()
    }

    fn render_tailscale_peers_block(
        &self,
        tailscale: Option<&TailscaleStatus>,
        configured_hub: &str,
        is_client: bool,
        synced_names: &HashSet<String>,
        theme: SyncStatusTheme<'_>,
    ) -> AnyElement {
        let palette = theme.palette;
        let t = self.l10n();

        let machines: Vec<&TailscalePeer> = tailscale
            .filter(|ts| ts.available)
            .map(|ts| sorted_tailscale_machines(ts, configured_hub))
            .unwrap_or_default();
        let online_count = machines.iter().filter(|m| m.online).count();
        let total_count = machines.len();

        let header = match (tailscale, t.0) {
            (Some(ts), UiLanguage::En) if ts.available => {
                format!("TAILSCALE MACHINES ({online_count}/{total_count} online)")
            }
            (Some(ts), UiLanguage::Ja) if ts.available => {
                format!("TAILSCALE で見えているマシン ({online_count}/{total_count} オンライン)")
            }
            (Some(ts), UiLanguage::Zh) if ts.available => {
                format!("TAILSCALE 可见设备 ({online_count}/{total_count} 在线)")
            }
            (Some(ts), UiLanguage::Ko) if ts.available => {
                format!("TAILSCALE에서 보이는 기기 ({online_count}/{total_count} 온라인)")
            }
            _ => t
                .pick(
                    "TAILSCALE MACHINES",
                    "TAILSCALE で見えているマシン",
                    "TAILSCALE 可见设备",
                    "TAILSCALE에서 보이는 기기",
                )
                .to_string(),
        };

        let ts_badge = match tailscale {
            Some(ts) if ts.online => Some((
                t.pick("Online", "接続中", "在线", "온라인").to_string(),
                theme.green,
            )),
            Some(ts) => {
                let detail = ts.backend_state.trim();
                let label = if detail.is_empty() {
                    t.pick("Offline", "未接続", "离线", "오프라인").to_string()
                } else {
                    format!(
                        "{} ({detail})",
                        t.pick("Offline", "未接続", "离线", "오프라인")
                    )
                };
                Some((label, theme.amber))
            }
            None => None,
        };

        div()
            .id("sync-tailscale-peers")
            .test_support()
            .v_flex()
            .gap_1()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.muted))
                            .child(header),
                    )
                    .when_some(ts_badge, |row, (label, color)| {
                        row.child(status_badge(label, color, true))
                    }),
            )
            .when(machines.is_empty(), |el| {
                let empty_text = match tailscale {
                    None => t.pick(
                        "Checking Tailscale…",
                        "Tailscale を確認中…",
                        "正在检查 Tailscale…",
                        "Tailscale 확인 중…",
                    ),
                    Some(ts) if !ts.available => t.pick(
                        "Tailscale CLI was not detected or is offline. Install and sign in to Tailscale to see tailnet machines.",
                        "Tailscale CLI が見つからないか未接続です。Tailscale を起動・ログインすると同じ tailnet 上のマシンが表示されます。",
                        "未检测到 Tailscale CLI 或尚未连接。安装并登录 Tailscale 后即可看到同一 tailnet 下的设备。",
                        "Tailscale CLI를 찾을 수 없거나 연결되지 않았습니다. Tailscale에 로그인하면 같은 tailnet의 기기가 표시됩니다.",
                    ),
                    Some(_) => t.pick(
                        "No machines visible on your tailnet yet.",
                        "tailnet 上に他のマシンが見えていません。",
                        "当前 tailnet 中未发现可见设备。",
                        "현재 tailnet에 보이는 기기가 없습니다.",
                    ),
                };
                el.child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(theme.inner)
                        .border_1()
                        .border_color(hex_alpha(palette.border, 0.5))
                        .text_xs()
                        .text_color(rgb(palette.muted))
                        .child(empty_text),
                )
            })
            .when(!machines.is_empty(), |el| {
                el.child(
                    div()
                        .v_flex()
                        .gap_1()
                        .children(machines.into_iter().enumerate().map(|(idx, peer)| {
                            let ip = peer_ipv4(peer);
                            let is_target_hub = is_client
                                && !peer.is_self
                                && peer_matches_hub(peer, configured_hub);
                            let is_synced = !peer.is_self
                                && synced_names.contains(&normalize_host(&peer.host_name));
                            let dot_color = if peer.online {
                                theme.green
                            } else {
                                palette.muted
                            };
                            let status_text = if peer.online {
                                t.pick("Online", "オンライン", "在线", "온라인")
                            } else {
                                t.pick("Offline", "オフライン", "离线", "오프라인")
                            };
                            let display_name = if peer.host_name.trim().is_empty() {
                                peer.dns_name.trim_end_matches('.').to_string()
                            } else {
                                peer.host_name.clone()
                            };
                            div()
                                .id(("tailscale-peer-row", idx))
                                .test_support()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(theme.inner)
                                .border_1()
                                .border_color(if is_target_hub {
                                    hex_alpha(theme.hub_purple, 0.45)
                                } else {
                                    hex_alpha(palette.border, 0.6)
                                })
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .w(px(7.0))
                                                .h(px(7.0))
                                                .rounded_full()
                                                .bg(rgb(dot_color)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(if peer.online || peer.is_self {
                                                    FontWeight::MEDIUM
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(if peer.online || peer.is_self {
                                                    rgb(palette.foreground)
                                                } else {
                                                    rgb(palette.muted)
                                                })
                                                .truncate()
                                                .child(display_name),
                                        )
                                        .when(peer.is_self, |row| {
                                            row.child(small_tag(
                                                t.pick(
                                                    "This machine",
                                                    "このマシン",
                                                    "本机",
                                                    "이 기기",
                                                ),
                                                palette.accent,
                                            ))
                                        })
                                        .when(is_target_hub, |row| {
                                            row.child(small_tag(
                                                t.pick(
                                                    "Target Hub",
                                                    "接続先 Hub",
                                                    "目标 Hub",
                                                    "대상 Hub",
                                                ),
                                                theme.hub_purple,
                                            ))
                                        })
                                        .when(is_synced && !is_target_hub, |row| {
                                            row.child(small_tag(
                                                t.pick("Synced", "同期済", "已同步", "동기화됨"),
                                                theme.green,
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .text_xs()
                                        .when(!peer.os.trim().is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .text_color(rgb(palette.muted))
                                                    .child(peer.os.clone()),
                                            )
                                        })
                                        .when(!ip.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .text_color(rgb(palette.muted))
                                                    .child(ip.to_string()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(dot_color))
                                                .child(status_text),
                                        ),
                                )
                        })),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{peer_matches_hub, sorted_tailscale_machines};
    use kopipe_core::{TailscalePeer, TailscaleStatus};

    fn sample_peer(host: &str, dns: &str, ip: &str, online: bool, is_self: bool) -> TailscalePeer {
        TailscalePeer {
            host_name: host.into(),
            dns_name: dns.into(),
            tailscale_ips: vec![ip.into()],
            os: "linux".into(),
            online,
            active: online,
            is_self,
        }
    }

    #[test]
    fn peer_matches_hub_handles_hostname_dns_ip_and_optional_port() {
        let peer = sample_peer("omarchy", "omarchy.tail1234.ts.net.", "100.64.0.1", true, false);
        assert!(peer_matches_hub(&peer, "omarchy"));
        assert!(peer_matches_hub(&peer, "OMARCHY:7384"));
        assert!(peer_matches_hub(&peer, "omarchy.tail1234.ts.net"));
        assert!(peer_matches_hub(&peer, "omarchy.tail1234.ts.net:7384"));
        assert!(peer_matches_hub(&peer, "100.64.0.1"));
        assert!(peer_matches_hub(&peer, "100.64.0.1:7384"));
        assert!(!peer_matches_hub(&peer, "omatop"));
        assert!(!peer_matches_hub(&peer, ""));
    }

    #[test]
    fn sorted_tailscale_machines_orders_self_hub_online_offline() {
        let ts = TailscaleStatus {
            available: true,
            online: true,
            backend_state: "Running".into(),
            self_node: Some(sample_peer("omatop", "omatop.ts.net.", "100.64.0.2", true, true)),
            peers: vec![
                sample_peer("zeta-off", "zeta.ts.net.", "100.64.0.9", false, false),
                sample_peer("beta-on", "beta.ts.net.", "100.64.0.3", true, false),
                sample_peer("omarchy", "omarchy.ts.net.", "100.64.0.1", true, false),
                sample_peer("alpha-on", "alpha.ts.net.", "100.64.0.4", true, false),
            ],
        };
        let names: Vec<&str> = sorted_tailscale_machines(&ts, "omarchy")
            .into_iter()
            .map(|p| p.host_name.as_str())
            .collect();
        assert_eq!(names, vec!["omatop", "omarchy", "alpha-on", "beta-on", "zeta-off"]);
    }
}
