use crate::{KopipeWindow, chrome, hex_alpha, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::i18n::L10n;
use kopipe_core::{
    NearbyMachine, NearbyState, SetupFailure, SetupOutcome, SetupPlan, SetupRequest, SetupStage,
    SyncPeerRecord, SyncProblem, SyncProblemKind, SyncRole, SyncSetupState,
    TailscalePeer, ThemePalette,
};

use super::sync_setup::SyncAct;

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

fn peer_matches_hub(peer: &TailscalePeer, configured_hub: &str) -> bool {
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

/// One computer in the picture of who syncs with whom.
struct Node {
    name: String,
    this: bool,
    /// `None` until it has synced once.
    last_synced_ms: Option<i64>,
}

fn same_machine(a: &str, b: &str) -> bool {
    let short = |name: &str| {
        let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
        name.split('.').next().unwrap_or_default().to_string()
    };
    short(a) == short(b)
}

/// The hub and its clients. A client learns about the others from the hub.
fn topology(
    sync: &kopipe_core::SyncConfig,
    own_name: &str,
    own_success_ms: Option<i64>,
    peers: &[SyncPeerRecord],
    tailscale: Option<&kopipe_core::TailscaleStatus>,
) -> (Node, bool, Vec<Node>) {
    let own = Node { name: own_name.into(), this: true, last_synced_ms: own_success_ms };
    let node = |peer: &SyncPeerRecord| Node {
        name: peer.hostname.clone(),
        this: false,
        last_synced_ms: Some(peer.last_synced_at_ms),
    };
    let is_hub = |peer: &&SyncPeerRecord| matches!(peer.role.as_str(), "hub" | "relay");
    // Entries without a role are left over from old logs and may no longer sync.
    let others = peers.iter().filter(|peer| peer.role == "client").map(node);
    if sync.role == SyncRole::Hub {
        return (own, sync.relay_only, others.collect());
    }
    let configured = strip_optional_port(&sync.hub);
    // An IP address in the settings gets its name from Tailscale.
    let name = tailscale
        .and_then(|status| status.peers.iter().find(|peer| peer_matches_hub(peer, &sync.hub)))
        .map_or(configured, |peer| peer.host_name.as_str());
    let known = peers.iter().filter(is_hub).find(|peer| same_machine(&peer.hostname, name));
    let hub = known.map_or_else(
        || Node { name: name.split('.').next().unwrap_or(name).into(), this: false, last_synced_ms: None },
        node,
    );
    let relay = known.is_some_and(|peer| peer.role == "relay");
    let clients = std::iter::once(own)
        .chain(others.filter(|other| !same_machine(&other.name, &hub.name)))
        .collect();
    (hub, relay, clients)
}

fn fill(text: &str, peer: &str) -> String {
    text.replace("{}", peer)
}

fn plan_effect(t: L10n, request: &SetupRequest) -> String {
    let text = match (request.plan, request.incoming) {
        (SetupPlan::PeerHub, false) => t.pick(
            "{} will be the hub. You can search and paste synced clips there too.",
            "{} がハブになります。同期した履歴は {} でも検索して貼り付けられます。",
            "{} 将成为中心。你也可以在那里搜索和粘贴同步的内容。",
            "{} 컴퓨터가 허브가 됩니다. 동기화된 클립을 그곳에서도 검색하고 붙여넣을 수 있습니다.",
        ),
        (SetupPlan::PeerHub, true) => t.pick(
            "This computer will be the hub and keep a copy of what you sync.",
            "このパソコンがハブになり、同期した内容を保存します。",
            "这台电脑将成为中心，并保存同步的内容。",
            "이 컴퓨터가 허브가 되어 동기화된 내용을 보관합니다.",
        ),
        (SetupPlan::PeerRelay, false) => t.pick(
            "{} will pass on encrypted data. It can’t read your clips.",
            "{} は暗号化したデータを中継します。履歴の中身は読めません。",
            "{} 只转发加密数据，无法读取你的内容。",
            "{} 컴퓨터는 암호화된 데이터만 전달하며 내용을 읽을 수 없습니다.",
        ),
        (SetupPlan::PeerRelay, true) => t.pick(
            "This computer will pass on encrypted data. Synced clips won’t appear here.",
            "このパソコンは暗号化したデータを中継します。同期した履歴はここには表示されません。",
            "这台电脑只转发加密数据，不会显示同步的内容。",
            "이 컴퓨터는 암호화된 데이터만 전달합니다. 동기화된 클립은 여기에 표시되지 않습니다.",
        ),
        (SetupPlan::PeerClient, false) | (SetupPlan::Join, true) => t.pick(
            "{} will sync with your computers and can read synced clips.",
            "{} が同期に加わり、同期した履歴を読めるようになります。",
            "{} 将加入同步，并可以读取同步的内容。",
            "{} 컴퓨터가 동기화에 참여하여 동기화된 클립을 읽을 수 있습니다.",
        ),
        (SetupPlan::PeerClient, true) | (SetupPlan::Join, false) => t.pick(
            "This computer will sync with {} and the computers connected to it.",
            "このパソコンが、{} とその同期相手に加わります。",
            "这台电脑将与 {} 及其已连接的电脑同步。",
            "이 컴퓨터가 {} 및 연결된 컴퓨터와 동기화됩니다.",
        ),
    };
    fill(text, &request.peer)
}

fn failure_text(t: L10n, peer: &str, reason: SetupFailure, detail: &str) -> String {
    let text = match reason {
        SetupFailure::Unreachable => t.pick(
            "Can’t reach {}. Open Settings → Sync there and try again. A firewall may also block port 7386.",
            "{} に接続できません。相手の「設定 → 同期」を開いて、もう一度お試しください。ファイアウォールがポート 7386 を止めている場合もあります。",
            "无法连接 {}。请在那台电脑上打开“设置 → 同步”后重试。防火墙也可能阻止了端口 7386。",
            "{}에 연결할 수 없습니다. 그 컴퓨터에서 설정 → 동기화를 열고 다시 시도하세요. 방화벽이 포트 7386을 막고 있을 수도 있습니다.",
        ),
        SetupFailure::Busy => t.pick(
            "{} is already answering another request. Finish or cancel it there first.",
            "{} は別の接続を確認中です。先にそちらを完了するか、取り消してください。",
            "{} 正在处理另一个请求。请先在那里完成或取消。",
            "{} 컴퓨터가 다른 요청을 처리하고 있습니다. 먼저 완료하거나 취소하세요.",
        ),
        SetupFailure::Declined => t.pick(
            "The connection with {} was canceled. Nothing changed.",
            "{} との接続は取り消されました。設定は変わっていません。",
            "与 {} 的连接已取消。没有任何更改。",
            "{}와(과)의 연결이 취소되었습니다. 변경된 내용은 없습니다.",
        ),
        SetupFailure::TimedOut => t.pick(
            "The request with {} timed out. Try again.",
            "{} との接続は時間切れになりました。もう一度お試しください。",
            "与 {} 的连接请求已超时。请重试。",
            "{}와(과)의 연결 요청 시간이 초과되었습니다. 다시 시도하세요.",
        ),
        SetupFailure::Changed => t.pick(
            "The sync settings on {} have changed, or its kopipe is another version. Check it and try again.",
            "{} の同期設定が変わったか、kopipe のバージョンが違います。確認して、もう一度お試しください。",
            "{} 的同步设置已更改，或 kopipe 版本不同。请检查后重试。",
            "{}의 동기화 설정이 바뀌었거나 kopipe 버전이 다릅니다. 확인 후 다시 시도하세요.",
        ),
        SetupFailure::Failed => t.pick(
            "Couldn’t finish connecting to {}.",
            "{} との接続を完了できませんでした。",
            "无法完成与 {} 的连接。",
            "{}와(과)의 연결을 완료하지 못했습니다.",
        ),
    };
    let text = fill(text, peer);
    if reason == SetupFailure::Failed && !detail.is_empty() {
        return format!("{text} ({detail})");
    }
    text
}

fn problem_text(t: L10n, hub: &str, problem: &SyncProblem) -> String {
    let text = match problem.kind {
        SyncProblemKind::Tailscale => t.pick(
            "Tailscale isn’t connected. Changes stay here and sync later.",
            "Tailscale が接続されていません。変更はここに保存され、あとで同期します。",
            "Tailscale 未连接。更改会保存在这里，稍后同步。",
            "Tailscale이 연결되어 있지 않습니다. 변경 내용은 보관했다가 나중에 동기화합니다.",
        ),
        SyncProblemKind::Unreachable => t.pick(
            "Can’t reach {}. Changes stay here and sync later. If it is on, check that kopipe runs there and that its firewall allows port 7384.",
            "{} に接続できません。変更はここに保存され、あとで同期します。相手の電源が入っている場合は、kopipe が動いているか、ファイアウォールがポート 7384 を許可しているかを確認してください。",
            "无法连接 {}。更改会保存在这里，稍后同步。如果它已开机，请检查 kopipe 是否在运行，以及防火墙是否允许端口 7384。",
            "{}에 연결할 수 없습니다. 변경 내용은 보관했다가 나중에 동기화합니다. 켜져 있다면 kopipe가 실행 중인지, 방화벽이 포트 7384를 허용하는지 확인하세요.",
        ),
        SyncProblemKind::KeyMismatch => t.pick(
            "{} uses another Sync Key, so sync has stopped. Turn sync off on this computer, save, and connect again.",
            "{} と同期鍵が違うため、同期を止めました。このパソコンの同期をオフにして保存し、接続し直してください。",
            "{} 使用不同的同步密钥，同步已停止。请在这台电脑上关闭同步并保存，然后重新连接。",
            "{}의 동기화 키가 달라 동기화를 중지했습니다. 이 컴퓨터에서 동기화를 끄고 저장한 뒤 다시 연결하세요.",
        ),
        SyncProblemKind::NoKey => t.pick(
            "This computer has no Sync Key yet. Connect a computer to create one.",
            "このパソコンにはまだ同期鍵がありません。相手と接続すると作られます。",
            "此电脑还没有同步密钥。连接另一台电脑后会自动创建。",
            "이 컴퓨터에는 아직 동기화 키가 없습니다. 다른 컴퓨터와 연결하면 만들어집니다.",
        ),
        SyncProblemKind::Unauthorized => t.pick(
            "{} refused this computer. Turn sync off here, save, and connect again.",
            "{} に接続を拒否されました。このパソコンの同期をオフにして保存し、接続し直してください。",
            "{} 拒绝了这台电脑。请在此关闭同步并保存，然后重新连接。",
            "{} 컴퓨터가 연결을 거부했습니다. 여기에서 동기화를 끄고 저장한 뒤 다시 연결하세요.",
        ),
        SyncProblemKind::Other => return problem.detail.clone(),
    };
    fill(text, hub)
}

impl KopipeWindow {
    pub(super) fn render_sync_status_dashboard(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let theme = SyncStatusTheme::new(palette, self.inner_alpha());
        let setup = self.sync_setup.as_ref();
        let configured = self.sync_configured();

        div()
            .id("sync-status-dashboard")
            .test_support()
            .flex_shrink_0()
            .v_flex()
            .gap_3()
            .p_3()
            .rounded_lg()
            .bg(self.surface_alpha())
            .border_1()
            .border_color(rgb(palette.border))
            .child(self.render_sync_header(configured, theme, cx))
            .when_some(setup.and_then(|setup| setup.request.as_ref()), |el, request| {
                el.child(self.render_setup_request(request, theme, cx))
            })
            .when_some(setup.and_then(|setup| setup.outcome.as_ref()), |el, outcome| {
                el.child(self.render_setup_outcome(outcome, theme, cx))
            })
            .when(configured, |el| el.child(self.render_topology(theme)))
            // Nothing else to do while two people compare a number.
            .when(setup.is_none_or(|setup| setup.request.is_none()), |el| {
                el.child(self.render_nearby_machines(setup, configured, theme, cx))
            })
            .into_any_element()
    }

    fn render_sync_header(
        &self,
        configured: bool,
        theme: SyncStatusTheme<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;
        let t = self.l10n();
        let problem = self.sync_setup.as_ref().and_then(|setup| setup.health.problem.as_ref());
        let (state, color) = if !configured {
            (t.pick("Not set up", "未設定", "未设置", "설정 안 됨"), palette.muted)
        } else if problem.is_some() {
            (t.pick("Needs attention", "確認が必要", "需要检查", "확인 필요"), theme.amber)
        } else {
            (t.pick("On", "オン", "已开启", "켜짐"), theme.green)
        };
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.foreground))
                    .child(icons::icon_glyph(icons::SYNC, rgb(palette.accent)))
                    .child(t.pick("Your computers", "同期するパソコン", "你的电脑", "내 컴퓨터"))
                    .child(status_badge(state, color, true)),
            )
            .when(configured && self.app.config.sync.role == SyncRole::Client, |el| {
                el.child(
                    chrome::button(
                        "sync-dashboard-now-btn",
                        icons::SYNC,
                        t.pick("Sync now", "今すぐ同期", "立即同步", "지금 동기화"),
                        None,
                        chrome::ButtonTone::Secondary,
                        palette,
                    )
                    .text_xs()
                    .test_support()
                    .on_click(cx.listener(|this, _, _, cx| this.trigger_sync_now_action(cx))),
                )
            })
            .into_any_element()
    }

    fn act_button(
        &self,
        act: SyncAct,
        icon: &'static str,
        label: &str,
        tone: chrome::ButtonTone,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = match act {
            SyncAct::Confirm => "sync-confirm",
            SyncAct::Dismiss => "sync-dismiss",
            _ => "sync-cancel",
        };
        let focused = self.focused_sync_act().as_ref() == Some(&act);
        chrome::button(id, icon, label, None, tone, &self.palette)
            .text_sm()
            .test_support()
            .when(focused, |el| el.border_color(rgb(self.palette.foreground)))
            .on_click(cx.listener(move |this, _, _, cx| this.run_sync_act(act.clone(), cx)))
    }

    fn render_setup_request(
        &self,
        request: &SetupRequest,
        theme: SyncStatusTheme<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;
        let t = self.l10n();
        let coded = !request.code.is_empty();
        let title = if !coded {
            t.pick("Connecting to {}…", "{} に接続中…", "正在连接 {}…", "{}에 연결 중…")
        } else if request.confirmed {
            t.pick(
                "Now choose “Numbers match” on {}",
                "{} の画面でも「番号が同じ」を押してください",
                "请在 {} 上也选择“数字一致”",
                "{}에서도 ‘번호가 같음’을 선택하세요",
            )
        } else if request.incoming {
            t.pick(
                "{} wants to connect to this computer",
                "{} がこのパソコンと接続しようとしています",
                "{} 想要连接这台电脑",
                "{} 컴퓨터가 이 컴퓨터에 연결하려고 합니다",
            )
        } else {
            t.pick(
                "Does {} show the same number?",
                "{} の画面にも同じ番号が出ていますか？",
                "{} 上显示的数字相同吗？",
                "{}에도 같은 번호가 표시되나요?",
            )
        };
        let send_focused = self.focused_sync_act() == Some(SyncAct::SendExisting);
        let send = self.sync_send_existing;
        let note = |text: String, color: u32| div().text_xs().text_color(rgb(color)).child(text);
        div()
            .id("sync-request")
            .test_support()
            .v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .bg(theme.inner)
            .border_1()
            .border_color(rgb(palette.accent))
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.foreground))
                    .child(fill(title, &request.peer)),
            )
            .child(note(plan_effect(t, request), palette.muted))
            .when(coded, |el| {
                el.child(
                    div()
                        .id("sync-code")
                        .test_support()
                        .h_flex()
                        .justify_center()
                        .py_2()
                        .text_3xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.accent))
                        .child(match request.code.split_at_checked(3) {
                            Some((left, right)) => format!("{left} {right}"),
                            None => request.code.clone(),
                        }),
                )
            })
            .when(coded && !request.confirmed, |el| {
                el.child(note(
                    t.pick(
                        "Continue only if both screens show this number.",
                        "両方の画面に同じ番号が出ているときだけ続けてください。",
                        "仅当两台电脑显示相同数字时才继续。",
                        "두 화면에 같은 번호가 표시될 때만 계속하세요.",
                    )
                    .into(),
                    palette.foreground,
                ))
                .when(request.replaces_key, |el| {
                    el.child(note(
                        t.pick(
                            "This computer already has a Sync Key. The shared one will replace it.",
                            "このパソコンに保存されている同期鍵は、共有する鍵に置き換わります。",
                            "这台电脑已有同步密钥，将被共享密钥替换。",
                            "이 컴퓨터에 있는 동기화 키가 공유 키로 바뀝니다.",
                        )
                        .into(),
                        theme.amber,
                    ))
                })
                .when(self.offers_existing(request), |el| {
                    el.child(
                        div()
                            .id("sync-send-existing")
                            .test_support()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(if send_focused { rgb(palette.accent) } else { rgba(0) })
                            .text_sm()
                            .text_color(rgb(palette.foreground))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_sync_act(SyncAct::SendExisting, cx);
                            }))
                            .child(icons::icon_glyph(
                                if send { icons::TOGGLE_ON } else { icons::TOGGLE_OFF },
                                rgb(if send { palette.accent } else { palette.muted }),
                            ))
                            .child(t.pick(
                                "Also share what is already saved on this computer",
                                "このパソコンに保存済みの履歴も共有する",
                                "同时共享这台电脑上已保存的内容",
                                "이 컴퓨터에 이미 저장된 내용도 공유",
                            )),
                    )
                })
            })
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(self.act_button(
                        SyncAct::Cancel,
                        icons::CLOSE,
                        t.pick("Cancel", "キャンセル", "取消", "취소"),
                        chrome::ButtonTone::Secondary,
                        cx,
                    ))
                    .when(coded && !request.confirmed, |el| {
                        el.child(self.act_button(
                            SyncAct::Confirm,
                            icons::CHECK,
                            t.pick("Numbers match", "番号が同じ", "数字一致", "번호가 같음"),
                            chrome::ButtonTone::Primary,
                            cx,
                        ))
                    }),
            )
            .into_any_element()
    }

    fn render_setup_outcome(
        &self,
        outcome: &SetupOutcome,
        theme: SyncStatusTheme<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.l10n();
        let (text, color, icon) = match outcome {
            SetupOutcome::Connected { peer } => (
                fill(
                    t.pick(
                        "Connected to {}. Your computers now sync on their own.",
                        "{} と接続しました。これからは自動で同期します。",
                        "已连接 {}。之后会自动同步。",
                        "{}에 연결했습니다. 이제 자동으로 동기화합니다.",
                    ),
                    peer,
                ),
                theme.green,
                icons::CHECK,
            ),
            SetupOutcome::Failed { peer, reason, detail } => {
                (failure_text(t, peer, *reason, detail), theme.amber, icons::WARN)
            }
        };
        div()
            .id("sync-outcome")
            .test_support()
            .h_flex()
            .items_center()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(hex_alpha(color, 0.12))
            .border_1()
            .border_color(hex_alpha(color, 0.42))
            .text_sm()
            .text_color(rgb(theme.palette.foreground))
            .child(icons::icon_glyph(icon, rgb(color)))
            .child(div().flex_1().min_w_0().child(text))
            .child(self.act_button(
                SyncAct::Dismiss,
                icons::CLOSE,
                t.close(),
                chrome::ButtonTone::Ghost,
                cx,
            ))
            .into_any_element()
    }

    fn render_topology(&self, theme: SyncStatusTheme<'_>) -> AnyElement {
        let palette = theme.palette;
        let t = self.l10n();
        let sync = &self.app.config.sync;
        let snapshot = self.sync_dashboard.as_ref();
        let health = self.sync_setup.as_ref().map(|setup| &setup.health);
        let own_name = snapshot
            .map(|snapshot| snapshot.local_hostname.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.app.hostname);
        let (hub, relay, clients) = topology(
            sync,
            own_name,
            health.and_then(|health| health.last_success_ms),
            snapshot.map_or(&[], |snapshot| &snapshot.synced_peers),
            snapshot.map(|snapshot| &snapshot.tailscale),
        );
        let problem = health.and_then(|health| health.problem.as_ref());
        let now = now_ms();
        let is_hub = sync.role == SyncRole::Hub;
        let line = hex_alpha(palette.muted, 0.6);

        let card = |node: &Node, role: &'static str, color: u32| {
            let recent = node.last_synced_ms.is_some_and(|at| now - at < 5 * 60_000);
            let dot = if node.this {
                if problem.is_some() { theme.amber } else { theme.green }
            } else if recent && problem.is_none() {
                theme.green
            } else {
                palette.muted
            };
            let detail = match node.last_synced_ms {
                _ if node.this && is_hub => None,
                Some(at) => Some(t.relative_time(now, at)),
                None => Some(
                    t.pick("Not synced yet", "まだ同期していません", "尚未同步", "아직 동기화 안 됨").into(),
                ),
            };
            div()
                .v_flex()
                .gap_0p5()
                .min_w_0()
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .bg(theme.inner)
                .border_1()
                .border_color(if node.this { rgb(palette.accent) } else { hex_alpha(color, 0.45) })
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().flex_shrink_0().w(px(7.)).h(px(7.)).rounded_full().bg(rgb(dot)))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.foreground))
                                .child(node.name.clone()),
                        )
                        .when(!role.is_empty(), |el| el.child(small_tag(role, color)))
                        .when(node.this, |el| {
                            el.child(small_tag(
                                t.pick("This computer", "このパソコン", "这台电脑", "이 컴퓨터"),
                                palette.accent,
                            ))
                        }),
                )
                .when_some(detail, |el, detail| {
                    el.child(div().text_xs().text_color(rgb(palette.muted)).child(detail))
                })
        };

        let hub_role = if relay {
            t.pick("Relay only", "リレー専用", "仅中继", "릴레이 전용")
        } else {
            t.pick("Hub", "ハブ", "中心", "허브")
        };
        let last = clients.len().saturating_sub(1);
        let picture = div()
            .id("sync-topology")
            .test_support()
            .h_flex()
            .items_center()
            .child(card(&hub, hub_role, theme.hub_purple).flex_shrink_0().max_w(relative(0.45)))
            .child(div().flex_shrink_0().w(px(18.)).h(px(2.)).bg(line))
            .map(|el| {
                if clients.is_empty() {
                    return el.child(
                        div().pl_2().text_xs().text_color(rgb(palette.muted)).child(t.pick(
                            "No other computer has synced yet",
                            "まだほかのパソコンは同期していません",
                            "还没有其他电脑同步过",
                            "아직 동기화한 다른 컴퓨터가 없습니다",
                        )),
                    );
                }
                el.child(div().v_flex().flex_1().min_w_0().children(clients.iter().enumerate().map(
                    |(index, client)| {
                        // The upright line runs from the middle of the first row to the middle of the last.
                        let upright = |visible: bool| {
                            div().flex_1().w(px(2.)).when(visible, |el| el.bg(line))
                        };
                        div()
                            .id(("sync-node", index))
                            .test_support()
                            .h_flex()
                            .items_center()
                            .child(
                                div()
                                    .v_flex()
                                    .flex_shrink_0()
                                    .self_stretch()
                                    .child(upright(index > 0))
                                    .child(upright(index < last)),
                            )
                            .child(div().flex_shrink_0().ml(px(-2.)).w(px(18.)).h(px(2.)).bg(line))
                            .child(div().min_w_0().py_1().child(card(client, "", palette.border)))
                    },
                )))
            });

        let pending = snapshot.map_or(0, |snapshot| snapshot.pending_local_events);
        let facts = [
            (!is_hub && pending > 0).then(|| {
                format!(
                    "{}: {pending}",
                    t.pick("Waiting to send", "送信待ち", "等待发送", "보내기 대기")
                )
            }),
            snapshot.and_then(|snapshot| {
                let status = &snapshot.sync_key_status;
                let place = match status.location {
                    _ if is_hub && sync.relay_only => return None,
                    kopipe_store::KeyLocation::OsKeyring => {
                        t.pick("OS keyring", "OS のキーリング", "系统钥匙串", "OS 키링")
                    }
                    kopipe_store::KeyLocation::File => {
                        t.pick("sync.key file", "sync.key ファイル", "sync.key 文件", "sync.key 파일")
                    }
                    kopipe_store::KeyLocation::NotInitialized => {
                        t.pick("missing", "ありません", "缺失", "없음")
                    }
                };
                Some(format!("{}: {place}", t.pick("Sync Key", "同期鍵", "同步密钥", "동기화 키")))
            }),
            Some(
                t.pick("End-to-end encrypted", "エンドツーエンド暗号化", "端到端加密", "종단 간 암호화")
                    .into(),
            ),
        ];
        div()
            .v_flex()
            .gap_2()
            .child(picture)
            .when_some(problem, |el, problem| {
                el.child(
                    div()
                        .id("sync-problem")
                        .test_support()
                        .h_flex()
                        .items_start()
                        .gap_1p5()
                        .text_xs()
                        .text_color(rgb(theme.amber))
                        .child(icons::icon_glyph(icons::WARN, rgb(theme.amber)))
                        .child(div().flex_1().min_w_0().child(problem_text(t, &hub.name, problem))),
                )
            })
            .child(
                div()
                    .id("sync-dashboard-e2ee")
                    .test_support()
                    .text_xs()
                    .text_color(rgb(palette.muted))
                    .child(facts.into_iter().flatten().collect::<Vec<String>>().join("  ·  ")),
            )
            .into_any_element()
    }

    fn render_nearby_machines(
        &self,
        setup: Option<&SyncSetupState>,
        configured: bool,
        theme: SyncStatusTheme<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;
        let t = self.l10n();
        let title = if configured {
            t.pick("Add a computer", "パソコンを追加", "添加电脑", "컴퓨터 추가")
        } else {
            t.pick(
                "Choose a computer to sync with",
                "同期する相手を選ぶ",
                "选择要同步的电脑",
                "동기화할 컴퓨터 선택",
            )
        };
        let relay = setup.is_some_and(|setup| setup.stage == SetupStage::Relay);
        let hint = match setup {
            _ if self.sync_setup_failed => t.pick(
                "kopipe’s background service isn’t answering. Restart kopipe and open this page again.",
                "kopipe の常駐サービスが応答しません。kopipe を再起動して、この画面を開き直してください。",
                "kopipe 后台服务没有响应。请重启 kopipe 并重新打开此页面。",
                "kopipe 백그라운드 서비스가 응답하지 않습니다. kopipe를 다시 시작하고 이 화면을 다시 여세요.",
            ),
            None => t.pick(
                "Looking for computers…",
                "パソコンを探しています…",
                "正在查找电脑…",
                "컴퓨터를 찾는 중…",
            ),
            _ if relay => t.pick(
                "This computer doesn’t have the Sync Key. Add computers from one that syncs with it.",
                "このパソコンは同期鍵を持ちません。追加するときは、同期しているほかのパソコンから行ってください。",
                "这台电脑没有同步密钥。请从与它同步的电脑上添加。",
                "이 컴퓨터에는 동기화 키가 없습니다. 이 컴퓨터와 동기화하는 컴퓨터에서 추가하세요.",
            ),
            Some(setup) if setup.machines.is_empty() && !setup.visible => t.pick(
                "Tailscale isn’t connected. Start it and sign in on both computers.",
                "Tailscale が接続されていません。両方のパソコンで起動し、ログインしてください。",
                "Tailscale 未连接。请在两台电脑上启动并登录。",
                "Tailscale이 연결되어 있지 않습니다. 두 컴퓨터에서 실행하고 로그인하세요.",
            ),
            Some(_) => t.pick(
                "Open Settings → Sync on the other computer too. Both must be in your Tailscale network.",
                "相手のパソコンでも「設定 → 同期」を開いてください。両方が同じ Tailscale ネットワークにある必要があります。",
                "请在另一台电脑上也打开“设置 → 同步”。两台电脑都要在你的 Tailscale 网络中。",
                "다른 컴퓨터에서도 설정 → 동기화를 여세요. 두 컴퓨터가 같은 Tailscale 네트워크에 있어야 합니다.",
            ),
        };
        // The picture above already shows those that sync, unless one has been reset.
        let synced = |machine: &NearbyMachine| {
            configured
                && self.plans_for(machine).is_empty()
                && self.sync_dashboard.as_ref().is_some_and(|snapshot| {
                    snapshot.synced_peers.iter().any(|peer| {
                        !peer.role.is_empty() && same_machine(&peer.hostname, &machine.name)
                    })
                })
        };
        let mut machines = if relay { Vec::new() } else { self.sorted_nearby() };
        machines.retain(|machine| !synced(machine));
        div()
            .id("sync-nearby")
            .test_support()
            .v_flex()
            .gap_1p5()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.foreground))
                    .child(title),
            )
            .child(div().text_xs().text_color(rgb(palette.muted)).child(hint))
            .children(
                machines
                    .into_iter()
                    .enumerate()
                    .map(|(index, machine)| self.render_nearby_machine(index, machine, theme, cx)),
            )
            .into_any_element()
    }

    fn render_nearby_machine(
        &self,
        index: usize,
        machine: &NearbyMachine,
        theme: SyncStatusTheme<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;
        let t = self.l10n();
        let plans = self.plans_for(machine);
        let connects = !plans.is_empty() && self.sync_can_ask();
        let open = connects && self.sync_open_machine.as_ref() == Some(&machine.ip);
        let act = SyncAct::Machine(machine.ip.clone());
        let focused = self.focused_sync_act().as_ref() == Some(&act);
        let hover_bg = hex_alpha(palette.selection_bg, 0.45);
        let (status, color) = match machine.state {
            NearbyState::Ready { .. } if !plans.is_empty() => {
                (t.pick("Ready", "接続できます", "可连接", "연결 가능"), theme.green)
            }
            NearbyState::Ready { stage: SetupStage::Relay } => (
                t.pick(
                    "Relay. Connect to a computer that uses it",
                    "リレー専用。これを使うパソコンに接続してください",
                    "中继。请连接使用它的电脑",
                    "릴레이. 이를 사용하는 컴퓨터에 연결하세요",
                ),
                palette.muted,
            ),
            NearbyState::Ready { .. } => (
                t.pick("Already set up", "同期を設定済み", "已设置同步", "동기화 설정됨"),
                palette.muted,
            ),
            NearbyState::NoReply => (
                t.pick(
                    "Open Settings → Sync there",
                    "相手の「設定 → 同期」を開いてください",
                    "请在那里打开“设置 → 同步”",
                    "그 컴퓨터에서 설정 → 동기화를 여세요",
                ),
                palette.muted,
            ),
            NearbyState::Checking => (
                t.pick("Checking…", "確認中…", "检查中…", "확인 중…"),
                palette.muted,
            ),
            NearbyState::Offline => (
                t.pick("Offline", "オフライン", "离线", "오프라인"),
                palette.muted,
            ),
        };
        let row = div()
            .id(("sync-machine", index))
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
            .border_color(if focused || open {
                rgb(palette.accent)
            } else {
                hex_alpha(palette.border, 0.6)
            })
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if machine.state == NearbyState::Offline {
                                palette.muted
                            } else {
                                palette.foreground
                            }))
                            .child(machine.name.clone()),
                    )
                    .child(div().text_xs().text_color(rgb(palette.muted)).child(machine.os.clone())),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(rgb(color))
                    .child(status)
                    .when(connects, |el| {
                        el.child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .bg(rgb(palette.accent))
                                .text_color(rgb(palette.background))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t.pick("Connect", "接続", "连接", "연결")),
                        )
                    }),
            )
            .when(connects, |el| {
                el.cursor_pointer().hover(move |s| s.bg(hover_bg)).on_click(cx.listener(
                    move |this, _, _, cx| this.run_sync_act(act.clone(), cx),
                ))
            });
        div()
            .v_flex()
            .gap_1p5()
            .child(row)
            .when(open, |el| el.child(self.render_plan_choices(machine, &plans, theme, cx)))
            .into_any_element()
    }

    fn render_plan_choices(
        &self,
        machine: &NearbyMachine,
        plans: &[SetupPlan],
        theme: SyncStatusTheme<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;
        let t = self.l10n();
        let hover_bg = hex_alpha(palette.selection_bg, 0.45);
        div()
            .id("sync-plans")
            .test_support()
            .v_flex()
            .gap_1p5()
            .pl_4()
            .child(div().text_xs().text_color(rgb(palette.foreground)).child(t.pick(
                "One computer passes changes to the others. Which one is on most of the time?",
                "1 台が変更をほかのパソコンに届けます。いちばん長く電源が入っているのはどれですか？",
                "一台电脑负责把更改传给其他电脑。哪台开机时间最长？",
                "한 대가 변경 내용을 다른 컴퓨터에 전달합니다. 가장 오래 켜져 있는 컴퓨터는 무엇인가요?",
            )))
            .children(plans.iter().enumerate().map(|(index, plan)| {
                let (title, detail) = match plan {
                    SetupPlan::PeerHub => (
                        fill(t.pick("{} (hub)", "{}（ハブ）", "{}（中心）", "{} (허브)"), &machine.name),
                        t.pick(
                            "You can search and paste synced clips there too.",
                            "同期した履歴を、そのパソコンでも検索して貼り付けられます。",
                            "你也可以在那里搜索和粘贴同步的内容。",
                            "동기화된 클립을 그곳에서도 검색하고 붙여넣을 수 있습니다.",
                        ),
                    ),
                    SetupPlan::PeerRelay => (
                        fill(
                            t.pick("{} (relay only)", "{}（リレー専用）", "{}（仅中继）", "{} (릴레이 전용)"),
                            &machine.name,
                        ),
                        t.pick(
                            "It passes on encrypted data and can’t read your clips.",
                            "暗号化したデータを中継します。そのパソコンでは中身を読めません。",
                            "它只转发加密数据，无法读取你的内容。",
                            "암호화된 데이터만 전달하며 내용을 읽을 수 없습니다.",
                        ),
                    ),
                    _ => (
                        t.pick(
                            "This computer (hub)",
                            "このパソコン（ハブ）",
                            "这台电脑（中心）",
                            "이 컴퓨터 (허브)",
                        )
                        .into(),
                        t.pick(
                            "Other computers sync while this one is on.",
                            "このパソコンの電源が入っている間、ほかのパソコンと同期します。",
                            "这台电脑开机时，其他电脑即可同步。",
                            "이 컴퓨터가 켜져 있는 동안 다른 컴퓨터가 동기화합니다.",
                        ),
                    ),
                };
                let act = SyncAct::Plan(machine.ip.clone(), *plan);
                let focused = self.focused_sync_act().as_ref() == Some(&act);
                div()
                    .id(("sync-plan", index))
                    .test_support()
                    .v_flex()
                    .gap_0p5()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .bg(theme.inner)
                    .border_1()
                    .border_color(if focused {
                        rgb(palette.accent)
                    } else {
                        hex_alpha(palette.border, 0.8)
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.run_sync_act(act.clone(), cx)))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.foreground))
                            .child(title),
                    )
                    .child(div().text_xs().text_color(rgb(palette.muted)).child(detail))
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Node, peer_matches_hub, topology};
    use kopipe_core::{SyncConfig, SyncPeerRecord, SyncRole, TailscalePeer, TailscaleStatus};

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
    fn the_picture_shows_the_hub_and_every_client_once() {
        let peer = |name: &str, role: &str| SyncPeerRecord {
            host_id: name.into(),
            hostname: name.into(),
            role: role.into(),
            last_synced_at_ms: 5,
            last_pushed_events: 0,
            last_pulled_events: 0,
            total_events: 0,
        };
        let names = |nodes: &[Node]| nodes.iter().map(|node| node.name.clone()).collect::<Vec<_>>();
        let peers = [peer("omarchy", "relay"), peer("macbook", "client"), peer("old-hub", "hub"), peer("gone", "")];
        let mut sync = SyncConfig { hub: "omarchy.tail1234.ts.net:7384".into(), ..Default::default() };
        let (hub, relay, clients) = topology(&sync, "omatop", Some(9), &peers, None);
        assert_eq!((hub.name.as_str(), hub.last_synced_ms, relay), ("omarchy", Some(5), true));
        assert_eq!(names(&clients), ["omatop", "macbook"]);
        assert!(clients[0].this);

        // A hub that has never answered still has its place.
        let (hub, relay, clients) = topology(&sync, "omatop", None, &[], None);
        assert_eq!((hub.name.as_str(), hub.last_synced_ms, relay), ("omarchy", None, false));
        assert_eq!(names(&clients), ["omatop"]);

        // An IP address gets its name from Tailscale.
        sync.hub = "100.64.0.1".into();
        let mut status = TailscaleStatus::unavailable("");
        status.peers = vec![sample_peer("omarchy", "omarchy.ts.net.", "100.64.0.1", true, false)];
        let (hub, ..) = topology(&sync, "omatop", None, &peers, Some(&status));
        assert_eq!(hub.name, "omarchy");

        sync.role = SyncRole::Hub;
        let (hub, relay, clients) = topology(&sync, "omatop", None, &peers, None);
        assert!(hub.this && !relay);
        assert_eq!(names(&clients), ["macbook"]);
    }
}
