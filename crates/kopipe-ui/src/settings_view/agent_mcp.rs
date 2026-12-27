use super::SettingValue;
use crate::{KopipeWindow, backend, chrome, hex_alpha, icons};
use gpui_kit::component::*;
use gpui_kit::*;
use kopipe_core::{PasteStrategy, SecretAccessPolicy};

impl KopipeWindow {
    pub(super) fn render_settings_agent_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        let t = self.l10n();
        let pol = draft.mcp.secret_access_policy;
        let policy_options = vec![
            (
                t.pick("Ask", "毎回確認", "每次询问", "매번 묻기"),
                pol == SecretAccessPolicy::Ask,
            ),
            (
                t.pick("Session", "セッション許可", "本次会话", "세션 허용"),
                pol == SecretAccessPolicy::AllowSession,
            ),
            (
                t.pick("Deny", "常に拒否", "始终拒绝", "항상 거부"),
                pol == SecretAccessPolicy::Deny,
            ),
        ];
        let setup_commands: [(&'static str, &'static str); 4] = [
            (
                t.pick(
                    "CLI + Skill (zero token overhead)",
                    "CLI + Skill（トークン消費なし）",
                    "CLI + Skill（无额外令牌开销）",
                    "CLI + Skill (토큰 오버헤드 없음)",
                ),
                "npx skills add Kairi/kopipe",
            ),
            (
                t.pick(
                    "MCP for shared bundles",
                    "共有バンドル専用 MCP",
                    "仅共享上下文包的 MCP",
                    "공유 번들 전용 MCP",
                ),
                "kopipe mcp --bundle-only install --target all",
            ),
            (
                t.pick(
                    "Tailscale remote MCP client JSON",
                    "Tailscale リモート MCP 設定 JSON",
                    "Tailscale 远程 MCP 客户端 JSON",
                    "Tailscale 원격 MCP 클라이언트 JSON",
                ),
                "kopipe mcp print-config --tailscale",
            ),
            (
                t.pick("Audit log", "監査ログ", "审计日志", "감사 로그"),
                "kopipe secret audit",
            ),
        ];
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "mcp-secret-policy",
                t.pick(
                    "Agent Secret Access Permission",
                    "エージェントのシークレット利用許可",
                    "AI 助手密钥访问权限",
                    "에이전트 시크릿 접근 권한",
                ),
                t.pick(
                    "Controls what happens when an AI agent requests a secret via `secret_get` or `kopipe secret exec`. All attempts are audit-logged.",
                    "AI エージェントが `secret_get` や `kopipe secret exec` でシークレットを要求したときの動作を選びます。要求はすべて監査ログに記録されます。",
                    "控制 AI 助手通过 `secret_get` 或 `kopipe secret exec` 请求密钥时的处理方式。所有请求都会记录到审计日志。",
                    "AI 에이전트가 `secret_get` 또는 `kopipe secret exec`로 시크릿을 요청할 때의 동작을 설정합니다. 모든 시도는 감사 로그에 기록됩니다.",
                ),
                SettingValue::Segmented {
                    options: policy_options,
                    on_pick: |this, oi| {
                        this.settings_draft.mcp.secret_access_policy = [
                            SecretAccessPolicy::Ask,
                            SecretAccessPolicy::AllowSession,
                            SecretAccessPolicy::Deny,
                        ][oi.min(2)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                1,
                "mcp-readonly",
                t.pick(
                    "MCP Default Read-Only Mode",
                    "MCP の既定を読み取り専用にする",
                    "MCP 默认只读模式",
                    "MCP 기본 읽기 전용 모드",
                ),
                t.pick(
                    "Disable write tools (clipboard_write, snippet_save, snippet_delete, clipboard_pin) when running `kopipe mcp`.",
                    "`kopipe mcp` の実行時に書き込みツール（clipboard_write・snippet_save・snippet_delete・clipboard_pin）を無効にします。",
                    "运行 `kopipe mcp` 时禁用写入工具（clipboard_write、snippet_save、snippet_delete、clipboard_pin）。",
                    "`kopipe mcp` 실행 시 쓰기 도구(clipboard_write, snippet_save, snippet_delete, clipboard_pin)를 비활성화합니다.",
                ),
                SettingValue::Toggle(draft.mcp.default_read_only),
                cx,
            ))
            .child(self.setting_card(
                2,
                "agent-cap-enabled",
                t.pick(
                    "Auto-Capture Agent Prompts & Responses",
                    "エージェントのプロンプトと応答を自動記録",
                    "自动记录 AI 助手提示词与回复",
                    "에이전트 프롬프트 및 응답 자동 기록",
                ),
                t.pick(
                    "Automatically record prompts and AI agent replies into kopipe history via `kopipe hook`.",
                    "`kopipe hook` 経由でプロンプトと AI エージェントの応答を kopipe の履歴へ自動で記録します。",
                    "通过 `kopipe hook` 自动将提示词和 AI 助手回复记录到 kopipe 历史。",
                    "`kopipe hook`를 통해 프롬프트와 AI 에이전트 응답을 kopipe 기록에 자동으로 저장합니다.",
                ),
                SettingValue::Toggle(draft.agent_capture.enabled),
                cx,
            ))
            .child(self.setting_card(
                3,
                "agent-cap-copy-resp",
                t.pick(
                    "Auto-Copy Agent Responses to Clipboard",
                    "エージェントの応答をクリップボードへ自動コピー",
                    "自动将 AI 助手回复复制到剪贴板",
                    "에이전트 응답을 클립보드에 자동 복사",
                ),
                t.pick(
                    "Copy the agent's latest reply directly to the live OS clipboard so you can paste it immediately.",
                    "エージェントの最新の応答を OS のクリップボードへ自動でコピーし、すぐ貼り付けられるようにします。",
                    "将 AI 助手的最新回复直接复制到系统剪贴板，方便立即粘贴。",
                    "에이전트의 최신 응답을 바로 붙여넣을 수 있도록 OS 클립보드에 자동으로 복사합니다.",
                ),
                SettingValue::Toggle(draft.agent_capture.copy_response_to_clipboard),
                cx,
            ))
            .child(self.setting_card(
                4,
                "agent-cap-copy-prompt",
                t.pick(
                    "Auto-Copy Prompts to Clipboard",
                    "プロンプトをクリップボードへ自動コピー",
                    "自动将提示词复制到剪贴板",
                    "프롬프트를 클립보드에 자동 복사",
                ),
                t.pick(
                    "Also copy your submitted prompts to the live OS clipboard (when off, prompts are still saved in kopipe history).",
                    "送信したプロンプトも OS のクリップボードへコピーします（オフでも kopipe の履歴には保存されます）。",
                    "也将提交的提示词复制到系统剪贴板（关闭时仍会保存在 kopipe 历史中）。",
                    "입력한 프롬프트도 OS 클립보드에 복사합니다(꺼도 kopipe 기록에는 저장됩니다).",
                ),
                SettingValue::Toggle(draft.agent_capture.copy_prompt_to_clipboard),
                cx,
            ))
            .child(self.setting_card(
                5,
                "mcp-ts-enabled",
                t.pick(
                    "Tailscale HTTP MCP Server",
                    "Tailscale HTTP MCP サーバー",
                    "Tailscale HTTP MCP 服务器",
                    "Tailscale HTTP MCP 서버",
                ),
                t.pick(
                    "Serve Streamable HTTP MCP over your Tailscale IP while daemon runs. Secret Vault tools are unconditionally disabled.",
                    "daemon 実行中に Tailscale IP 上で Streamable HTTP MCP を公開します。シークレットツールは常に無効です。",
                    "daemon 运行时在 Tailscale IP 上提供 Streamable HTTP MCP。密钥库工具始终禁用。",
                    "데몬 실행 중 Tailscale IP에서 Streamable HTTP MCP를 제공합니다. 시크릿 도구는 항상 비활성화됩니다.",
                ),
                SettingValue::Toggle(draft.mcp.tailscale_enabled),
                cx,
            ))
            .child(self.setting_card(
                6,
                "mcp-ts-readonly",
                t.pick(
                    "Tailscale MCP Read-Only Mode",
                    "Tailscale MCP を読み取り専用にする",
                    "Tailscale MCP 只读模式",
                    "Tailscale MCP 읽기 전용 모드",
                ),
                t.pick(
                    "Disable clipboard and snippet write tools for remote Tailscale MCP clients.",
                    "リモートの Tailscale MCP クライアントからの書き込みツールを無効にします。",
                    "对远程 Tailscale MCP 客户端禁用剪贴板和片段写入工具。",
                    "원격 Tailscale MCP 클라이언트의 클립보드 및 스니펫 쓰기 도구를 비활성화합니다.",
                ),
                SettingValue::Toggle(draft.mcp.tailscale_read_only),
                cx,
            ))
            .child(self.setting_card(
                7,
                "mcp-ts-bundle-only",
                t.pick(
                    "Tailscale MCP Bundle-Only Mode",
                    "Tailscale MCP を共有バンドル専用にする",
                    "Tailscale MCP 仅限共享包模式",
                    "Tailscale MCP 공유 번들 전용 모드",
                ),
                t.pick(
                    "Restrict remote Tailscale MCP to `clipboard_get_bundle` with explicit share IDs only.",
                    "リモート Tailscale MCP を共有 ID 指定の `clipboard_get_bundle` のみに制限します。",
                    "将远程 Tailscale MCP 限制为仅允许凭共享 ID 调用 `clipboard_get_bundle`。",
                    "원격 Tailscale MCP를 공유 ID 기반 `clipboard_get_bundle` 전용으로 제한합니다.",
                ),
                SettingValue::Toggle(draft.mcp.tailscale_bundle_only),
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
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.accent))
                            .child(icons::icon_glyph(icons::ROBOT, rgb(palette.accent)))
                            .child(t.pick(
                                "CONNECTING AI CODING AGENTS",
                                "AI コーディングエージェントとの連携",
                                "连接 AI 编程助手",
                                "AI 코딩 에이전트 연결",
                            )),
                    )
                    .children(setup_commands.into_iter().enumerate().map(|(ci, (label, cmd))| {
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
                                        0 => "agent-cmd-copy-0",
                                        1 => "agent-cmd-copy-1",
                                        2 => "agent-cmd-copy-2",
                                        _ => "agent-cmd-copy-3",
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
                                    let msg = this.l10n().pick(
                                        "Command copied",
                                        "コマンドをコピーしました",
                                        "已复制命令",
                                        "명령어를 복사했습니다",
                                    );
                                    this.show_copy_result(write, msg, cx);
                                })),
                            )
                    })),
            )
            .into_any_element()
    }
}
