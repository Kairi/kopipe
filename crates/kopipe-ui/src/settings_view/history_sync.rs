use super::SettingValue;
use crate::{KopipeWindow, backend, chrome, hex_alpha, icons};
use gpui_kit::component::*;
use gpui_kit::*;
use kopipe_core::{DefaultPasteAction, HistoryConfig, PasteStrategy, SyncRole};

impl KopipeWindow {
    pub(super) fn render_settings_history_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.settings_draft;
        let t = self.l10n();
        let action_options = vec![
            (
                t.paste_label(),
                draft.paste.default_action == DefaultPasteAction::Paste,
            ),
            (
                t.pick("Copy only", "コピーのみ", "仅复制", "복사만"),
                draft.paste.default_action == DefaultPasteAction::CopyOnly,
            ),
        ];
        let max_items = draft.history.max_history_items;
        let max_value = if HistoryConfig::MAX_HISTORY_PRESETS.contains(&max_items) {
            SettingValue::Segmented {
                options: vec![
                    ("5k", max_items == 5_000),
                    ("10k", max_items == 10_000),
                    ("25k", max_items == 25_000),
                    ("50k", max_items == 50_000),
                ],
                on_pick: |this, oi| {
                    this.settings_draft.history.max_history_items =
                        HistoryConfig::MAX_HISTORY_PRESETS[oi.min(3)];
                },
            }
        } else {
            SettingValue::Choice(format!("{max_items}"))
        };
        let retention = draft.history.retention_days;
        let retention_options = vec![
            (t.pick("7d", "7日", "7天", "7일"), retention == 7),
            (t.pick("30d", "30日", "30天", "30일"), retention == 30),
            (t.pick("90d", "90日", "90天", "90일"), retention == 90),
            (t.pick("365d", "365日", "365天", "365일"), retention == 365),
        ];
        let export_dirs = ["~/Downloads", "~/Desktop", "~/Documents", "~/Pictures"];
        let export_value = if export_dirs.contains(&draft.ui.export_dir.as_str()) {
            let cur = draft.ui.export_dir.as_str();
            SettingValue::Segmented {
                options: vec![
                    ("Downloads", cur == "~/Downloads"),
                    ("Desktop", cur == "~/Desktop"),
                    ("Docs", cur == "~/Documents"),
                    ("Pics", cur == "~/Pictures"),
                ],
                on_pick: |this, oi| {
                    this.settings_draft.ui.export_dir =
                        ["~/Downloads", "~/Desktop", "~/Documents", "~/Pictures"][oi.min(3)]
                            .to_string();
                },
            }
        } else {
            SettingValue::Choice(draft.ui.export_dir.clone())
        };

        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "paste-default-action",
                t.pick(
                    "Default Enter Key Action",
                    "Enter キーの既定動作",
                    "Enter 键默认行为",
                    "Enter 키 기본 동작",
                ),
                t.pick(
                    "Choose whether pressing Enter immediately pastes into your previous app or only copies to clipboard.",
                    "Enter を押したとき直前のアプリへすぐ貼り付けるか、クリップボードにコピーするだけにするかを選びます。",
                    "选择按 Enter 时是立即粘贴到之前的应用程序，还是仅复制到剪贴板。",
                    "Enter를 눌렀을 때 이전 앱에 바로 붙여넣을지, 클립보드에 복사만 할지 선택합니다.",
                ),
                SettingValue::Segmented {
                    options: action_options,
                    on_pick: |this, oi| {
                        this.settings_draft.paste.default_action = if oi == 0 {
                            DefaultPasteAction::Paste
                        } else {
                            DefaultPasteAction::CopyOnly
                        };
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                1,
                "hist-max-items",
                t.pick(
                    "Maximum History Items",
                    "履歴の最大保存件数",
                    "最大历史记录数",
                    "최대 기록 수",
                ),
                t.pick(
                    "Move older unpinned clips to Bin. This limit does not affect notes in Later.",
                    "上限を超えた、ピン留めしていない履歴をゴミ箱へ移します。「後で貼る」の文章は対象外です。",
                    "将超出上限的未置顶记录移至回收站。不影响「稍后粘贴」中的内容。",
                    "한도를 넘은 미고정 기록을 휴지통으로 옮깁니다. '나중에' 탭의 글에는 적용되지 않습니다.",
                ),
                max_value,
                cx,
            ))
            .child(self.setting_card(
                2,
                "hist-retention",
                t.pick(
                    "History Retention Period",
                    "履歴の保持期間",
                    "历史保留期限",
                    "기록 보관 기간",
                ),
                t.pick(
                    "Move unpinned clips to Bin after this many days of inactivity. Notes in Later are kept.",
                    "ピン留めせず、指定した日数使わなかった履歴をゴミ箱へ移します。「後で貼る」の文章は残ります。",
                    "在指定天数未使用后，将未置顶记录移至回收站。「稍后粘贴」中的内容会保留。",
                    "지정한 일수 동안 사용하지 않은 미고정 기록을 휴지통으로 옮깁니다. '나중에' 탭의 글은 유지됩니다.",
                ),
                SettingValue::Segmented {
                    options: retention_options,
                    on_pick: |this, oi| {
                        this.settings_draft.history.retention_days =
                            [7, 30, 90, 365][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                3,
                "hist-export-dir",
                t.pick(
                    "Default File Export Folder",
                    "ファイル保存先の既定フォルダー",
                    "默认文件导出文件夹",
                    "기본 파일 저장 폴더",
                ),
                t.pick(
                    "Where Save to File (Ctrl+Shift+S) and kopipe export write files (custom path via: kopipe config set ui.export_dir <path>).",
                    "ファイル保存（Ctrl+Shift+S）や kopipe export の出力先です（任意のパスは kopipe config set ui.export_dir <path> で指定できます）。",
                    "保存为文件（Ctrl+Shift+S）与 kopipe export 的输出目录（自定义路径请运行 kopipe config set ui.export_dir <path>）。",
                    "파일 저장(Ctrl+Shift+S)과 kopipe export의 저장 경로입니다(사용자 지정 경로: kopipe config set ui.export_dir <path>).",
                ),
                export_value,
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn render_settings_sync_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        let sync = &draft.sync;
        let t = self.l10n();

        let role_options = vec![
            (
                t.pick("Client", "クライアント", "客户端", "클라이언트"),
                sync.role == SyncRole::Client,
            ),
            (
                t.pick("Hub", "ハブ", "中心 Hub", "허브"),
                sync.role == SyncRole::Hub,
            ),
        ];
        let interval = sync.interval_secs;
        let interval_options = vec![
            ("5s", interval == 5),
            ("15s", interval == 15),
            ("30s", interval == 30),
            ("60s", interval == 60),
        ];
        let ret = sync.event_retention_days;
        let ret_options = vec![
            (t.pick("7d", "7日", "7天", "7일"), ret == 7),
            (t.pick("30d", "30日", "30天", "30일"), ret == 30),
            (t.pick("90d", "90日", "90天", "90일"), ret == 90),
            (t.off_label(), ret == 0),
        ];
        let max_ev = sync.max_sync_events;
        let max_ev_options = vec![
            ("2000", max_ev == 2_000),
            ("10000", max_ev == 10_000),
            ("50000", max_ev == 50_000),
            (t.off_label(), max_ev == 0),
        ];

        let endpoint_summary = match sync.role {
            SyncRole::Client => {
                let hub_label = if sync.hub.trim().is_empty() {
                    t.pick("(hub not set)", "（ハブ未設定）", "（未设置 Hub）", "(허브 미설정)")
                } else {
                    sync.hub.as_str()
                };
                format!("hub={hub_label} · port={}", sync.port)
            }
            SyncRole::Hub => format!("bind={}:{}", sync.bind, sync.port),
        };
        let auth_label = if sync.auth_token.trim().is_empty() {
            t.pick("auth: tailnet ACL", "認証: Tailnet ACL", "认证: Tailnet ACL", "인증: Tailnet ACL")
        } else {
            t.pick("auth: Bearer token", "認証: Bearer トークン", "认证: Bearer 令牌", "인증: Bearer 토큰")
        };

        let sync_commands: [(&'static str, &'static str); 4] = [
            (
                t.pick(
                    "Set up this machine as E2EE Hub",
                    "このマシンを E2EE Hub に設定",
                    "将此设备设为 E2EE Hub",
                    "이 머신을 E2EE Hub로 설정",
                ),
                "kopipe sync init --hub",
            ),
            (
                t.pick(
                    "Set up Zero-Knowledge Relay-Only Hub (no Sync Key)",
                    "ゼロ知識リレー専用 Hub に設定（鍵なし）",
                    "设为零知识纯中继 Hub（不持有同步密钥）",
                    "제로지식 릴레이 전용 Hub로 설정 (키 없음)",
                ),
                "kopipe sync init --hub --relay-only",
            ),
            (
                t.pick(
                    "Connect as Client (import Sync Key via stdin)",
                    "Client として Hub に接続（標準入力で鍵をインポート）",
                    "作为客户端连接（通过标准输入导入同步密钥）",
                    "클라이언트로 연결 (표준 입력으로 동기화 키 가져오기)",
                ),
                "kopipe sync init --client <hub-host> --key-stdin",
            ),
            (
                t.pick(
                    "Sync now (with backfill)",
                    "今すぐ同期（既存データ含む）",
                    "立即同步（含历史回填）",
                    "지금 동기화(기존 데이터 포함)",
                ),
                "kopipe sync now --backfill",
            ),
        ];

        self.settings_cards()
            .gap_2()
            .child(self.render_sync_status_dashboard(cx))
            .child(self.setting_card(
                0,
                "sync-enabled",
                t.pick(
                    "Tailscale Sync",
                    "Tailscale 同期",
                    "Tailscale 同步",
                    "Tailscale 동기화",
                ),
                t.pick(
                    "Enable offline-first multi-machine sync over Tailscale. Secrets in Keyring are never synced.",
                    "Tailscale 経由のオフライン対応マルチマシン同期を有効にします。シークレットは一切同期されません。",
                    "启用基于 Tailscale 的离线优先多机同步。密钥库中的密钥绝不会同步。",
                    "Tailscale 기반 오프라인 우선 멀티머신 동기화를 활성화합니다. 시크릿은 절대 동기화되지 않습니다.",
                ),
                SettingValue::Toggle(sync.enabled),
                cx,
            ))
            .child(self.setting_card(
                1,
                "sync-role",
                t.pick(
                    "Sync Machine Role",
                    "同期ロール（Client / Hub）",
                    "同步角色（Client / Hub）",
                    "동기화 역할 (Client / Hub)",
                ),
                t.pick(
                    "Designate one always-on machine as Hub and other machines as Clients.",
                    "常時起動の 1 台を Hub、その他のマシンを Client として構成します。",
                    "指定一台常在线设备为 Hub，其余设备作为客户端。",
                    "항상 켜져 있는 1대를 Hub로, 나머지 기기를 클라이언트로 구성합니다.",
                ),
                SettingValue::Segmented {
                    options: role_options,
                    on_pick: |this, oi| {
                        this.settings_draft.sync.role = if oi == 0 {
                            SyncRole::Client
                        } else {
                            SyncRole::Hub
                        };
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                2,
                "sync-relay-only",
                t.pick(
                    "Zero-Knowledge Relay-Only Hub",
                    "ゼロ知識リレー専用 Hub モード",
                    "零知识纯中继 Hub 模式",
                    "제로지식 릴레이 전용 Hub 모드",
                ),
                t.pick(
                    "When running as Hub, store and relay only encrypted v2 envelopes and blobs without holding the Sync Key or writing to local history.",
                    "Hub 実行時に Sync Key を一切持たず、暗号化済みイベントと画像データのみを中継します（Hub のローカル履歴には保存されません）。",
                    "作为 Hub 运行时不持有同步密钥，仅存储和中继加密后的 v2 事件与图片数据（不会写入 Hub 本地历史）。",
                    "Hub 실행 시 동기화 키 없이 암호화된 v2 이벤트와 이미지만 중계합니다(Hub 로컬 기록에 저장되지 않음).",
                ),
                SettingValue::Toggle(sync.relay_only),
                cx,
            ))
            .child(self.setting_card(
                3,
                "sync-interval",
                t.pick("Sync Interval", "同期間隔", "同步间隔", "동기화 간격"),
                t.pick(
                    "How often a Sync Client pushes and pulls updates in the background.",
                    "Client モードでバックグラウンド同期を実行する間隔です。",
                    "客户端在后台推送和拉取更新的频率。",
                    "클라이언트가 백그라운드에서 업데이트를 주고받는 주기입니다.",
                ),
                SettingValue::Segmented {
                    options: interval_options,
                    on_pick: |this, oi| {
                        this.settings_draft.sync.interval_secs = [5, 15, 30, 60][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                4,
                "sync-history",
                t.pick(
                    "Sync Clipboard History",
                    "クリップボード履歴を同期",
                    "同步剪贴板历史",
                    "클립보드 기록 동기화",
                ),
                t.pick(
                    "Sync non-secret clipboard items and Later notes across machines.",
                    "機密以外のコピー履歴と「後で貼る」メモをマシン間で同期します。",
                    "在多台设备间同步非敏感剪贴板历史和稍后粘贴笔记。",
                    "민감하지 않은 클립보드 기록과 나중에 붙여넣기 메모를 동기화합니다.",
                ),
                SettingValue::Toggle(sync.sync_history),
                cx,
            ))
            .child(self.setting_card(
                5,
                "sync-snippets",
                t.pick(
                    "Sync Snippets & Folders",
                    "スニペットとフォルダーを同期",
                    "同步片段与文件夹",
                    "스니펫 및 폴더 동기화",
                ),
                t.pick(
                    "Keep reusable snippets and folder groups synchronized.",
                    "スニペットとフォルダー構成をマシン間で同期します。",
                    "保持常用片段和文件夹分组同步。",
                    "재사용 스니펫과 폴더 구성을 동기화합니다.",
                ),
                SettingValue::Toggle(sync.sync_snippets),
                cx,
            ))
            .child(self.setting_card(
                6,
                "sync-bundles",
                t.pick(
                    "Sync Context Bundles",
                    "コンテキストバンドルを同期",
                    "同步上下文包",
                    "컨텍스트 번들 동기화",
                ),
                t.pick(
                    "Sync bundle drafts and shared snapshots across machines.",
                    "バンドルの下書きと共有スナップショットをマシン間で同期します。",
                    "在多台设备间同步上下文包草稿和共享快照。",
                    "번들 초안과 공유 스냅샷을 기기 간에 동기화합니다.",
                ),
                SettingValue::Toggle(sync.sync_bundles),
                cx,
            ))
            .child(self.setting_card(
                7,
                "sync-shell",
                t.pick(
                    "Sync Shell History",
                    "シェル履歴を同期",
                    "同步终端历史",
                    "셸 기록 동기화",
                ),
                t.pick(
                    "Share non-secret shell commands recorded by kopipe shell hooks.",
                    "kopipe シェルフックで記録した機密以外のコマンド履歴を同期します。",
                    "同步由 kopipe 终端钩子记录的非敏感命令历史。",
                    "kopipe 셸 훅으로 기록된 비민감 명령어 기록을 동기화합니다.",
                ),
                SettingValue::Toggle(sync.sync_shell_history),
                cx,
            ))
            .child(self.setting_card(
                8,
                "sync-auto-copy",
                t.pick(
                    "Auto-Copy Remote Clips",
                    "他マシンの最新コピーを自動反映",
                    "自动复制远端最新剪贴项",
                    "원격 최신 클립 자동 복사",
                ),
                t.pick(
                    "Automatically place the newest remote copy onto your local OS clipboard.",
                    "他マシンから届いた最新コピーをローカルの OS クリップボードへ自動でセットします。",
                    "自动将最新同步的远端内容写入本地系统剪贴板。",
                    "다른 기기에서 동기화된 최신 복사 항목을 로컬 OS 클립보드에 자동 반영합니다.",
                ),
                SettingValue::Toggle(sync.auto_copy_remote),
                cx,
            ))
            .child(self.setting_card(
                9,
                "sync-retention",
                t.pick(
                    "Sync Event Log Retention",
                    "同期イベントログの保持期間",
                    "同步事件日志保留期限",
                    "동기화 이벤트 로그 보관 기간",
                ),
                t.pick(
                    "Automatically compact already-synced events older than this many days.",
                    "指定した日数より古い同期済みイベントログを自動でコンパクションします。",
                    "自动压缩早于此天数的已同步事件日志。",
                    "지정한 일수보다 오래된 동기화 완료 이벤트 로그를 자동으로 압축합니다.",
                ),
                SettingValue::Segmented {
                    options: ret_options,
                    on_pick: |this, oi| {
                        this.settings_draft.sync.event_retention_days = [7, 30, 90, 0][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                10,
                "sync-max-events",
                t.pick(
                    "Sync Event Log Max Events",
                    "同期イベントログの保持上限",
                    "同步事件日志最大条数",
                    "동기화 이벤트 로그 최대 건수",
                ),
                t.pick(
                    "Cap stored synced events before compacting the oldest entries (unsynced offline events are always kept).",
                    "同期済みイベントログの最大件数を制限します（未同期のオフラインイベントは常に保持されます）。",
                    "限制已同步事件日志的最大条数（未同步的离线事件始终保留）。",
                    "동기화된 이벤트 로그의 최대 건수를 제한합니다(미동기화 오프라인 이벤트는 항상 유지).",
                ),
                SettingValue::Segmented {
                    options: max_ev_options,
                    on_pick: |this, oi| {
                        this.settings_draft.sync.max_sync_events =
                            [2_000, 10_000, 50_000, 0][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(surf)
                    .border_1()
                    .border_color(rgb(palette.border))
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
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.accent))
                                    .child(icons::icon_glyph(icons::SYNC, rgb(palette.accent)))
                                    .child(t.pick(
                                        "TAILSCALE SYNC SETUP",
                                        "TAILSCALE 同期セットアップ",
                                        "TAILSCALE 同步配置",
                                        "TAILSCALE 동기화 설정",
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(format!("{endpoint_summary} · {auth_label}")),
                            ),
                    )
                    .children(sync_commands.into_iter().enumerate().map(|(ci, (label, cmd))| {
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(self.inner_alpha())
                            .border_1()
                            .border_color(hex_alpha(palette.border, 0.6))
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.foreground))
                                            .truncate()
                                            .child(cmd),
                                    ),
                            )
                            .child(
                                chrome::button(
                                    match ci {
                                        0 => "sync-cmd-copy-0",
                                        1 => "sync-cmd-copy-1",
                                        2 => "sync-cmd-copy-2",
                                        _ => "sync-cmd-copy-3",
                                    },
                                    icons::COPY,
                                    t.copy_btn(),
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let write = backend::paste_text(
                                        cmd.to_string(),
                                        PasteStrategy::CopyOnly,
                                        None,
                                    );
                                    let msg = this.l10n().command_copied();
                                    this.show_copy_result(write, msg, cx);
                                })),
                            )
                    })),
            )
            .into_any_element()
    }
}
