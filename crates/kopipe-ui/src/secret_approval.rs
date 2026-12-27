use crate::{KopipeWindow, chrome, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl KopipeWindow {
    pub(crate) fn render_secret_approval_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = &self.palette;
        let t = self.l10n();
        self.pending_approval.clone().map(|req| {
            let has_reason = req.reason.as_deref().is_some_and(|r| !r.trim().is_empty());
            let reason_text = req
                .reason
                .clone()
                .unwrap_or_else(|| t.pick("No reason provided", "理由の記載なし", "未提供理由", "사유 없음").to_string());
            div()
                .v_flex()
                .gap_2()
                .p_3()
                .rounded_lg()
                .bg(rgb(palette.surface))
                .border_1()
                .border_color(rgb(palette.accent))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.accent))
                                .child(icons::icon_glyph(
                                    icons::SHIELD_KEY,
                                    rgb(palette.accent),
                                ))
                                .child(format!(
                                    "{} · {}",
                                    t.pick("MCP secret access request", "MCP からのシークレット使用要求", "MCP 密钥访问请求", "MCP 시크릿 접근 요청"),
                                    req.requester
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child(req.masked_preview.clone()),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.foreground))
                        .child(format!("{} — {}", req.secret_label, reason_text)),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_2()
                        .text_xs()
                        .child(
                            chrome::button(
                                "approve-once-btn",
                                icons::CHECK,
                                t.allow_once(),
                                None,
                                chrome::ButtonTone::Primary,
                                palette,
                            )
                            .font_weight(FontWeight::SEMIBOLD)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.decide_approval("once", window, cx);
                            }))
                            .test_support(),
                        )
                        .child(
                            chrome::button(
                                "approve-15m-btn",
                                "",
                                t.allow_15m(),
                                None,
                                chrome::ButtonTone::Secondary,
                                palette,
                            )
                            .text_color(rgb(palette.accent))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.decide_approval("15m", window, cx);
                            }))
                            .test_support(),
                        )
                        .when(has_reason, |el| {
                            el.child(
                                chrome::button(
                                    "approve-cmd-btn",
                                    "",
                                    t.allow_command(),
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .text_color(rgb(palette.accent))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.decide_approval("command", window, cx);
                                }))
                                .test_support(),
                            )
                        })
                        .child(
                            chrome::button(
                                "approve-session-btn",
                                "",
                                t.allow_session(),
                                None,
                                chrome::ButtonTone::Secondary,
                                palette,
                            )
                            .text_color(rgb(palette.accent))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.decide_approval("session", window, cx);
                            }))
                            .test_support(),
                        )
                        .child(
                            chrome::button(
                                "deny-secret-btn",
                                icons::CLOSE,
                                t.deny(),
                                None,
                                chrome::ButtonTone::Danger,
                                palette,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.decide_approval("deny", window, cx);
                            }))
                            .test_support(),
                        ),
                )
                .into_any_element()
        })
    }
}
