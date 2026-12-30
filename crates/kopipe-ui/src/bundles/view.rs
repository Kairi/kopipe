use super::*;
use crate::{format_bytes, hex_alpha, icons, make_tooltip};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use kopipe_core::{BundleContent, ContentKind};

fn kind(content: &BundleContent) -> ContentKind {
    match content {
        BundleContent::Text { kind, .. } => *kind,
        BundleContent::Image { .. } => ContentKind::Image,
    }
}

fn line(text: &str) -> String {
    text.trim_start().chars().take(200).map(|ch| if ch.is_whitespace() { ' ' } else { ch }).collect()
}

impl BundleView {
    pub(super) fn status(&self, label: impl Into<SharedString>, glyph: &'static str) -> Div {
        div().h_flex().items_center().gap_1p5().text_xs()
            .text_color(rgb(self.palette.accent))
            .child(glyph).child(label.into())
    }

    pub(super) fn label(&self, title: impl Into<SharedString>) -> Div {
        div().text_xs().font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.palette.muted)).child(title.into())
    }

    pub(super) fn button(&self, id: &'static str, icon: &'static str, label: &str, primary: bool) -> Stateful<Div> {
        let tone = if primary { crate::chrome::ButtonTone::Primary } else { crate::chrome::ButtonTone::Secondary };
        crate::chrome::button(id, icon, label, None, tone, &self.palette)
            .whitespace_nowrap()
            .text_xs()
            .py_1p5()
    }

    fn key_btn(
        &self,
        id: &'static str,
        icon: &'static str,
        label: &str,
        key: Option<&str>,
        tone: crate::chrome::ButtonTone,
    ) -> Stateful<Div> {
        crate::chrome::button(id, icon, label, key, tone, &self.palette)
            .whitespace_nowrap()
            .text_xs()
            .py_1p5()
    }

    fn panel(&self) -> Div {
        div().v_flex().min_w_0().min_h_0().rounded_lg().border_1()
            .border_color(rgb(self.palette.border)).overflow_hidden()
    }

    fn tried(&self) -> &'static str {
        self.t.pick("Already tried", "試したこと", "尝试过的操作", "시도한 일")
    }

    fn next(&self) -> &'static str {
        self.t.pick("Next step", "次の一手", "下一步", "다음 단계")
    }

    fn materials(&self, n: usize) -> String {
        format!("{}  ·  {n}", self.t.pick("Items", "資料", "资料", "자료"))
    }

    fn private(&self) -> &'static str {
        self.t.pick("Private", "非公開", "私密", "비공개")
    }

    pub(super) fn shared(&self) -> &'static str {
        self.t.pick("Shared copy", "共有中の内容", "共享版本", "공유 버전")
    }

    fn remove_label(&self) -> &'static str {
        self.t.pick("Remove from bundle  Del", "資料から外す  Del", "从包中移除  Del", "번들에서 빼기  Del")
    }

    pub(super) fn revoke_label(&self) -> &'static str {
        self.t.pick("Revoke", "共有を停止", "撤销共享", "공유 중지")
    }

    pub(super) fn delete_label(&self) -> &'static str {
        self.t.pick("Delete bundle", "バンドルを削除", "删除上下文包", "번들 삭제")
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let (glyph, title) = match self.screen {
            Screen::Library => (icons::PACKAGE, t.saved_bundles()),
            Screen::Edit if self.draft.revision == 0 => (icons::PACKAGE, t.cmd_agent_bundle()),
            Screen::Edit => (icons::PACKAGE, t.pick("Edit bundle", "バンドルを編集", "编辑上下文包", "번들 편집")),
            Screen::Pick => (icons::PLUS, t.pick("Add from history", "履歴から追加", "从历史中添加", "기록에서 추가")),
            Screen::Review(_) => (icons::EYE, t.pick("Review what you'll share", "共有する内容を確認", "确认共享内容", "공유할 내용 확인")),
            Screen::Shared(_) => (icons::CHECK, t.pick("Shared via CLI and MCP", "CLI・MCP で共有中", "已通过 CLI 和 MCP 共享", "CLI 및 MCP로 공유 중")),
            Screen::Confirm { .. } => (icons::SHIELD_OUTLINE, t.pick("Confirm", "操作の確認", "确认操作", "확인")),
        };
        let edit = matches!(self.screen, Screen::Edit);
        let close = matches!(self.screen, Screen::Library | Screen::Edit);
        div().h_flex().flex_shrink_0().items_center().gap_3()
            .child(icons::icon_glyph(glyph, rgb(self.palette.accent)).text_lg())
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(title))
            .when(matches!(self.screen, Screen::Pick), |el| el.child(self.status(self.materials(self.draft.entries.len()), icons::PACKAGE)))
            .when(edit && self.draft.share_id.is_none(), |el| el.child(self.status(self.private(), icons::LOCK)))
            .when(edit && self.draft.share_id.is_some(), |el| el.child(
                self.key_btn("bundle-active-share", icons::EYE, self.shared(), Some("Ctrl+G"), crate::chrome::ButtonTone::Secondary)
                    .on_click(cx.listener(|this, _, w, cx| this.show_share(w, cx)))))
            .child(div().flex_1())
            .when(matches!(self.screen, Screen::Library), |el| {
                el.child(
                    self.key_btn(
                        "bundle-new-from-library",
                        icons::PLUS,
                        t.pick("New bundle", "新規バンドル", "新建上下文包", "새 번들"),
                        None,
                        crate::chrome::ButtonTone::Primary,
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.new_empty_bundle(w, cx)))
                    .test_support(),
                )
            })
            .when(edit && self.dirty(cx), |el| el.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(self.palette.accent))
                    .child(t.unsaved_badge()),
            ))
            .child(self.key_btn(
                "bundle-back",
                if close { icons::CLOSE } else { icons::UNDO },
                if close { t.close() } else { t.pick("Back", "戻る", "返回", "뒤로") },
                Some("Esc"),
                crate::chrome::ButtonTone::Secondary,
            )
            .on_click(cx.listener(|this, _, w, cx| this.back(w, cx))))
    }

    fn material_row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = &self.palette;
        let active = self.selected == index;
        let content = &self.draft.entries[index].content;
        let kind = kind(content);
        let summary = match content {
            BundleContent::Text { text, .. } => line(text),
            BundleContent::Image { png } => format!("PNG · {}", format_bytes(png.len() as u64)),
        };
        let hover = hex_alpha(p.selection_bg, 0.55);
        div().id(("bundle-material", index)).h_flex().flex_shrink_0().gap_2().px_2().py_2()
            .items_center().rounded_md().cursor_pointer().min_w_0().border_l_2()
            .border_color(if active { rgb(p.accent) } else { rgba(0) })
            .when(active, |el| el.bg(rgb(p.selection_bg)))
            .when(!active, |el| el.hover(move |el| el.bg(hover)))
            .child(self.label(format!("{:02}", index+1)))
            .child(icons::icon_glyph(icons::content_kind_icon(kind), icons::content_kind_color(kind, p)))
            .child(div().flex_1().min_w_0().truncate().when(kind == ContentKind::Url, |el| el.text_ellipsis_middle()).child(summary))
            .on_click(cx.listener(move |this, _, w, cx| this.select_entry(index, w, cx)))
    }

    fn material_control(&self, id: &'static str, glyph: &'static str, help: &'static str, enabled: bool) -> Stateful<Div> {
        let hover = rgb(self.palette.selection_bg);
        div().id(id).px_2().py_1().rounded_md().text_color(rgb(self.palette.foreground))
            .when(enabled, |el| el.cursor_pointer().hover(move |el| el.bg(hover)))
            .when(!enabled, |el| el.opacity(0.35))
            .tooltip(make_tooltip(help)).child(glyph)
    }

    fn material_list(&self, focused: bool, cx: &mut Context<Self>) -> Div {
        let len = self.draft.entries.len();
        let t = self.t;
        self.panel().flex_1()
            .when(focused, |el| el.border_color(rgb(self.palette.accent)))
            .child(div().h_flex().items_center().gap_1().px_2().py_1().flex_shrink_0()
                .bg(rgb(self.palette.surface))
                .child(self.label(self.materials(len)))
                .child(div().flex_1())
                .child(self.material_control("bundle-up", icons::CHEVRON_UP, t.pick("Move up  Alt+↑", "上へ  Alt+↑", "上移  Alt+↑", "위로  Alt+↑"), self.selected > 0)
                    .on_click(cx.listener(|this, _, w, cx| this.reorder(-1, w, cx))))
                .child(self.material_control("bundle-down", icons::CHEVRON_DOWN, t.pick("Move down  Alt+↓", "下へ  Alt+↓", "下移  Alt+↓", "아래로  Alt+↓"), self.selected + 1 < len)
                    .on_click(cx.listener(|this, _, w, cx| this.reorder(1, w, cx))))
                .child(self.material_control("bundle-remove", icons::CLOSE, self.remove_label(), len > 0)
                    .on_click(cx.listener(|this, _, w, cx| this.remove(w, cx)))))
            .child(div().id("bundle-materials").v_flex().flex_1().min_h_0().p_1p5().gap_1()
                .overflow_y_scroll().track_scroll(&self.materials_scroll)
                .when(len == 0 && !self.preparing, |el| el.child(div().p_2().child(self.label(t.pick("Add an item from history", "履歴から資料を追加できます", "从历史中添加资料", "기록에서 자료를 추가하세요")))))
                .children((0..len).map(|i| self.material_row(i, cx))))
            .child(div().h_flex().items_center().justify_between().gap_2().flex_shrink_0().p_2()
                .child(self.key_btn("bundle-pick", icons::PLUS, t.pick("Add", "追加", "添加", "추가"), Some("Ctrl+Shift+I"), crate::chrome::ButtonTone::Secondary)
                    .on_click(cx.listener(|this, _, w, cx| this.pick(w, cx))))
                .child(self.label(t.pick("Alt+↑↓ Move · Del Remove", "Alt+↑↓ 並べ替え · Del 外す", "Alt+↑↓ 移动 · Del 移除", "Alt+↑↓ 이동 · Del 빼기")).truncate()))
    }

    fn suggestions(&self, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let p = &self.palette;
        let hover = rgb(p.selection_bg);
        let choices = self.catalog.iter().flat_map(|c| c.choices.iter().enumerate())
            .take_while(|(_, c)| c.reason.is_some())
            .filter(|(_, c)| !Catalog::contains(&self.draft.entries, &c.source))
            .take(3)
            .collect::<Vec<_>>();
        let empty = if self.catalog_failed {
            t.pick("Couldn't read history", "履歴を読み込めません", "无法读取历史", "기록을 읽지 못했습니다")
        } else if self.catalog.is_none() {
            t.pick("Looking for related items…", "関連する資料を探しています…", "正在查找相关内容…", "관련 자료를 찾는 중…")
        } else {
            t.pick("No related items found", "関連する資料はありません", "没有相关内容", "관련 자료 없음")
        };
        div().v_flex().flex_shrink_0().gap_1().min_w_0()
            .child(div().h_flex().items_center().gap_2().px_1()
                .child(self.label(t.pick("Related", "関連候補", "相关建议", "관련 자료")))
                .child(div().flex_1())
                .child(self.label(t.pick("Only added on request", "選んだものだけを追加", "仅添加所选内容", "선택한 항목만 추가"))))
            .when(choices.is_empty(), |el| el.child(self.label(empty).p_2()))
            .children(choices.into_iter().map(|(index, choice)| {
                let s = &choice.source;
                let generation = Arc::downgrade(&self.results_generation);
                div().id(("bundle-suggest", index)).h_flex().items_center().gap_2().p_1p5()
                    .rounded_md().cursor_pointer().hover(move |el| el.bg(hover))
                    .child(icons::icon_glyph(icons::PLUS, rgb(p.accent)))
                    .child(div().flex_1().min_w_0().truncate().text_xs()
                        .when(s.kind() == ContentKind::Url, |el| el.text_ellipsis_middle())
                        .child(if s.kind() == ContentKind::Image { s.image_label(t) } else {line(s.text())}))
                    .child(self.label(choice.reason.unwrap().label(t)).text_color(rgb(p.accent)).flex_shrink_0())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if generation.strong_count() != 0 { this.add(index, false, w, cx); }
                    }))
            }))
    }

    fn body(&self, index: usize, content: &BundleContent, height: f32, cx: &mut Context<Self>) -> AnyElement {
        match content {
            BundleContent::Text { text, kind } => {
                let syntax = *kind == ContentKind::Code || crate::highlight::looks_like_code(text);
                div()
                    .w_full()
                    .flex_shrink_0()
                    .child(crate::highlight::styled_text_with_romaji(
                        text.clone(),
                        syntax,
                        "",
                        &self.palette,
                        false,
                    ))
                    .into_any_element()
            }
            BundleContent::Image { .. } => self.image_preview(index, height, cx),
        }
    }

    fn notes(&self, compact: bool) -> Div {
        let name = self.t.pick("Task name", "作業名", "任务名称", "작업 이름");
        let height = if compact { 46. } else { 74. };
        div().key_context("BundleFields").v_flex().gap_1p5().flex_shrink_0()
            .child(self.label(name))
            .child(div().id("bundle-name").child(Input::new(&self.fields.name).aria_label(name)))
            .child(self.label(self.tried()))
            .child(div().id("bundle-tried").h(px(height)).child(Textarea::new(&self.fields.tried).aria_label(self.tried()).h_full()))
            .child(self.label(self.next()))
            .child(div().id("bundle-next").h(px(height)).child(Textarea::new(&self.fields.next).aria_label(self.next()).h_full()))
    }

    fn editor(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let compact = window.viewport_size().height < px(535.);
        let focused = self.focus.is_focused(window);
        div().flex().flex_row().min_h_0().flex_1().gap_4()
            .child(div().v_flex().gap_3().w(relative(0.48)).min_h_0().min_w_0()
                .child(self.material_list(focused, cx))
                .when(!compact, |el| el.child(self.suggestions(cx))))
            .child(div().v_flex().min_w_0().min_h_0().flex_1().gap_3()
                .child(self.notes(compact))
                .when_some(self.draft.entries.get(self.selected), |el, entry| {
                    let kind = kind(&entry.content);
                    el.child(self.panel().flex_1()
                        .child(div().h_flex().items_center().gap_2().flex_shrink_0().px_3().py_1p5().bg(rgb(self.palette.surface))
                            .child(icons::icon_glyph(icons::content_kind_icon(kind), icons::content_kind_color(kind, &self.palette)))
                            .child(self.label(format!("{:02}   {}", self.selected + 1, self.t.content_kind(kind)))))
                        .child(div().id("bundle-preview").overflow_y_scroll().track_scroll(&self.preview_scroll)
                            .flex_1().min_h_0().p_3()
                            .child(self.body(self.selected, &entry.content, if compact { 100. } else { 180. }, cx))))
                }))
    }

    fn result_row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.t;
        let p = &self.palette;
        let active = Some(index) == self.cursor;
        let generation = Arc::downgrade(&self.results_generation);
        let hover = hex_alpha(p.selection_bg, 0.65);
        let (glyph, title, detail, status, is_added) = match &self.screen {
            Screen::Library => {
                let b = &self.library[index];
                let title = line(&b.name);
                let items = self.materials(b.entry_count);
                let note = if b.next.is_empty() {
                    if b.tried.is_empty() {
                        items
                    } else {
                        format!("{items}  ·  {} {}", self.tried(), line(&b.tried))
                    }
                } else {
                    format!("{items}  ·  {} {}", self.next(), line(&b.next))
                };
                let status = if b.share_id.is_some() {
                    t.pick("Has a shared copy", "共有済み", "另有共享版本", "공유 버전 있음")
                } else { self.private() };
                (icons::PACKAGE, title, note, status, false)
            }
            Screen::Pick => {
                let c = &self.catalog.as_ref().unwrap().choices[self.matches[index]];
                let s = &c.source;
                let title = if s.kind() == ContentKind::Image {
                    s.image_label(t)
                } else {
                    line(s.text())
                };
                let glyph = if s.id().is_none() { icons::TERMINAL } else { icons::content_kind_icon(s.kind()) };
                let note = format!("{}   {}", t.content_kind(s.kind()), line(s.app()));
                let added = Catalog::contains(&self.draft.entries, s);
                let status = if added {
                    t.pick("Added", "追加済み", "已添加", "추가됨")
                } else {
                    c.reason.map(|reason| reason.label(t)).unwrap_or_default()
                };
                (glyph, title, note, status, added)
            }
            _ => return div().id(("bundle-hidden", index)),
        };
        let query = self.results_query.as_ref();
        let title_el = if !query.trim().is_empty() {
            crate::highlight::match_text(title, query, p, self.config.features.romaji_search, active)
        } else {
            title.into_any_element()
        };
        div().id(("bundle-result", index)).w_full().h(px(66.)).h_flex().gap_3().px_3()
            .items_center().rounded_md().cursor_pointer().border_l_2()
            .border_color(if active {rgb(p.accent)} else {rgba(0)})
            .when(active, |el| el.bg(rgb(p.selection_bg)))
            .when(!active, |el| el.hover(move |el| el.bg(hover)))
            .child(icons::icon_glyph(glyph, rgb(if active { p.accent } else { p.muted })))
            .child(div().v_flex().flex_1().gap_1().min_w_0()
                .child(div().truncate().text_ellipsis_middle().font_weight(FontWeight::MEDIUM).child(title_el))
                .child(self.label(detail).truncate()))
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .when(is_added, |el| el.child(icons::icon_glyph(icons::CHECK, rgb(p.muted))))
                    .child(self.label(status).text_color(rgb(if is_added { p.muted } else { p.accent }))),
            )
            .on_click(cx.listener(move |this, _, w, cx| {
                if generation.strong_count() != 0 { this.choose(index, w, cx); }
            }))
    }

    fn results(&self, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let library = matches!(self.screen, Screen::Library);
        let n = self.result_count();
        let empty: SharedString = if self.searching() {
            t.searching().into()
        } else if !library && self.catalog_failed {
            t.pick("Couldn't read history. Go back and try again.", "履歴を読み込めません。戻ってやり直してください。", "无法读取历史，请返回重试。", "기록을 읽지 못했습니다. 뒤로 가서 다시 시도하세요.").into()
        } else if library && self.library_query.is_empty() {
            let select_key = self.config.keybindings.get(kopipe_core::UiKeyAction::SelectRow);
            match t.0 {
                kopipe_core::UiLanguage::En => format!("Select items with {select_key} or Shift+↑↓, then Ctrl+B to create a bundle."),
                kopipe_core::UiLanguage::Ja => format!("履歴で {select_key} や Shift+↑↓ で選び、Ctrl+B でバンドルを作れます。"),
                kopipe_core::UiLanguage::Zh => format!("在历史中按 {select_key} 或 Shift+↑↓ 选择，按 Ctrl+B 创建上下文包。"),
                kopipe_core::UiLanguage::Ko => format!("기록에서 {select_key}나 Shift+↑↓로 선택하고 Ctrl+B로 번들을 만드세요."),
            }
            .into()
        } else { t.empty_no_match().into() };
        div().v_flex().flex_1().min_h_0().gap_3()
            .child(div().key_context("BundleQuery").id("bundle-query").child(Input::new(&self.search).cleanable(true)
                .aria_label(t.pick("Search", "検索", "搜索", "검색")).disabled(self.busy)))
            .child(self.panel().flex_1().p_1()
                .when(n == 0, |el| {
                    el.items_center()
                        .justify_center()
                        .gap_3()
                        .p_4()
                        .child(icons::icon_glyph(
                            if library { icons::PACKAGE } else { icons::SEARCH },
                            rgb(self.palette.muted),
                        ).text_xl())
                        .child(self.label(empty))
                        .when(library && self.library_query.is_empty(), |el| {
                            el.child(
                                self.key_btn(
                                    "bundle-empty-new",
                                    icons::PLUS,
                                    t.pick("New bundle", "新規バンドル", "新建上下文包", "새 번들"),
                                    None,
                                    crate::chrome::ButtonTone::Primary,
                                )
                                .on_click(cx.listener(|this, _, w, cx| this.new_empty_bundle(w, cx))),
                            )
                        })
                })
                .when(n != 0, |el| el.child(
                    uniform_list("bundle-results", n, cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range.filter(|i| *i < this.result_count()).map(|i| this.result_row(i, cx)).collect()
                    })).track_scroll(&self.results_scroll).size_full()
                )))
            .when(!library && self.catalog.as_ref().is_some_and(|c| c.has_exclusions), |el| el.child(
                self.label(t.pick(
                    "Possible secrets, excluded sources and bundle references are hidden.",
                    "機密情報の疑いがある項目、除外対象、バンドルの参照は表示しません。",
                    "已隐藏疑似敏感信息、被排除的来源和上下文包引用。",
                    "민감한 정보로 의심되는 항목, 제외된 출처와 번들 참조는 표시하지 않습니다.",
                )).id("bundle-hidden").flex_shrink_0().test_support()))
    }

    fn reviewed<'a>(
        &self,
        name: &str,
        tried: &str,
        next: &str,
        entries: impl ExactSizeIterator<Item = &'a BundleContent>,
        cx: &mut Context<Self>,
    ) -> Div {
        let n = entries.len();
        let p = &self.palette;
        let note = |label, text: &str| {
            div().v_flex().gap_1().flex_shrink_0()
                .child(self.label(label))
                .child(text.to_owned())
        };
        div().v_flex().flex_1().min_h_0().gap_3()
            .when(self.images.has_images(), |el| el.child(self.image_notice(cx)))
            .child(div().id("bundle-review-contents").v_flex().flex_1().min_h_0().gap_3()
                .p_4().rounded_lg().border_1().border_color(rgb(p.border))
                .overflow_y_scroll().track_scroll(&self.review_scroll)
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).flex_shrink_0().child(name.to_owned()))
                .when(!tried.is_empty(), |el| el.child(note(self.tried(), tried)))
                .when(!next.is_empty(), |el| el.child(note(self.next(), next)))
                .child(self.label(self.materials(n)).flex_shrink_0())
                .children(entries.enumerate().map(|(i, content)| {
                    let k = kind(content);
                    div().v_flex().w_full().flex_shrink_0().p_3().gap_2().bg(rgb(p.surface)).rounded_md()
                        .child(self.status(format!("{:02}   {}", i+1, self.t.content_kind(k)), icons::content_kind_icon(k)))
                        .child(self.body(i, content, 344., cx))
                })))
    }

    fn skipped_notice(&self) -> String {
        let t = self.t;
        let n = &self.skipped;
        let mut parts = vec![format!("{} {}", t.pick("Skipped", "除外した資料", "已跳过", "제외된 항목"), n.total())];
        for (count, reason) in [
            (n.sensitive, t.pick("Possible secrets", "機密情報の疑い", "疑似敏感信息", "민감한 정보 의심")),
            (n.policy, t.pick("Excluded sources or share commands", "除外対象・共有コマンド", "排除的来源或共享命令", "제외된 출처 또는 공유 명령")),
            (n.unreadable, t.pick("Unreadable", "読み取り不可", "无法读取", "읽기 실패")),
        ] {
            if count > 0 { parts.push(format!("{reason} {count}")); }
        }
        parts.join("  ·  ")
    }

    fn secret_warning(&self, locations: &SecretLocations) -> Stateful<Div> {
        let t = self.t;
        let mut fields = Vec::new();
        if locations.name { fields.push(t.pick("Task name", "作業名", "任务名称", "작업 이름").to_owned()); }
        if locations.tried { fields.push(self.tried().to_owned()); }
        if locations.next { fields.push(self.next().to_owned()); }
        if !locations.items.is_empty() {
            let numbers = locations.items.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
            fields.push(format!("{} {numbers}", t.pick("Items", "資料", "资料", "자료")));
        }
        div().id("bundle-secret-warning").v_flex().flex_shrink_0().gap_1().p_2()
            .rounded_md().bg(rgb(self.palette.surface)).border_1().border_color(rgb(self.palette.accent))
            .child(self.status(t.pick("Possible secrets. Press Esc to edit or remove these before sharing.",
                "機密情報の疑いがあります。Esc で戻り、共有前に修正または削除できます。",
                "可能包含敏感信息。按 Esc 返回，可在共享前修改或删除。",
                "민감한 정보가 있을 수 있습니다. Esc로 돌아가 공유 전에 수정하거나 제거하세요."), icons::WARN))
            .child(div().id("bundle-secret-fields").text_xs().max_h(px(64.)).overflow_y_scroll().child(fields.join("  ·  ")))
    }

    fn review_content(&self, draft: &BundleDraft, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let prompt = if draft.share_id.is_some() {
            t.pick("Only this version will be available via CLI and MCP. The old ID will stop working.",
                "以下の内容で共有を更新します。以前の共有 ID は使えなくなります。",
                "将仅通过 CLI 和 MCP 提供以下内容。旧的共享 ID 将失效。",
                "이 버전만 CLI 및 MCP에서 사용할 수 있습니다. 이전 공유 ID는 만료됩니다.")
        } else {
            t.pick("Anyone with the ID and local CLI or MCP access can read these items and notes.",
                "共有 ID を知る人や AI は、この端末の CLI・MCP から以下の内容を取得できます。",
                "持有共享 ID 且能使用本机 CLI 或 MCP 的人可以读取以下内容。",
                "공유 ID와 이 기기의 CLI 또는 MCP 접근 권한이 있으면 아래 내용을 읽을 수 있습니다.")
        };
        div().v_flex().flex_1().min_h_0().gap_3()
            .child(self.status(prompt, icons::SHIELD_OUTLINE))
            .map(|el| match &self.review_check {
                Some(ReviewCheck::Ready(locations)) if locations.any() => el.child(self.secret_warning(locations).test_support()),
                Some(ReviewCheck::Ready(_)) => el,
                _ => el.child(self.status(t.pick("Checking for secrets…", "機密情報を確認中…", "正在检查敏感信息…", "민감한 정보 확인 중…"), icons::SYNC)),
            })
            .child(self.reviewed(&draft.name, &draft.tried, &draft.next, draft.entries.iter().map(|e| &e.content), cx))
    }

    fn share_content(&self, share: &SharedBundle, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let mcp_call = kopipe_core::bundle_mcp_call(share.id);
        div().v_flex().flex_1().min_h_0().gap_2p5()
            .child(div().h_flex().items_center().flex_shrink_0().gap_2()
                .child(div().flex_1().min_w_0().truncate().p_2().bg(rgb(self.palette.surface)).border_1().border_color(rgb(self.palette.border)).rounded_md()
                    .text_xs().text_color(rgb(self.palette.accent)).child(Self::command(share)))
                .child(self.key_btn("bundle-copy", icons::COPY, &format!("{} CLI", t.copy_btn()), Some("Ctrl+C"), crate::chrome::ButtonTone::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_command(cx))).test_support()))
            .child(div().h_flex().items_center().flex_shrink_0().gap_2()
                .child(div().flex_1().min_w_0().truncate().p_2().bg(rgb(self.palette.surface)).border_1().border_color(rgb(self.palette.border)).rounded_md()
                    .text_xs().text_color(rgb(self.palette.foreground)).child(mcp_call))
                .child(self.label("MCP").flex_shrink_0()))
            .child(self.label(t.pick("For access to shared bundles only, start MCP with kopipe mcp --bundle-only",
                "共有したバンドルだけにアクセスを限るには、kopipe mcp --bundle-only を使います。",
                "只允许访问已共享的上下文包，请使用 kopipe mcp --bundle-only",
                "공유된 번들만 허용하려면 kopipe mcp --bundle-only 로 실행하세요.")))
            .child(self.reviewed(&share.name, &share.tried, &share.next, share.entries.iter(), cx))
    }

    fn confirm_content(&self, action: Confirmation, library: bool) -> Div {
        let t = self.t;
        let p = &self.palette;
        let (title, description) = match action {
            Confirmation::Revoke => (t.pick("Revoke this ID?", "この共有 ID を無効にしますか？", "撤销此共享 ID？", "이 공유 ID를 해제할까요?"),
                t.pick("The saved bundle stays private. Copies already retrieved cannot be recalled.",
                    "自分用の保存内容は残ります。すでに取得されたコピーは取り消せません。",
                    "保存的私密版本将保留。已获取的副本无法收回。", "비공개 저장본은 남습니다. 이미 받은 사본은 회수할 수 없습니다.")),
            Confirmation::Delete => (t.pick("Delete this bundle?", "バンドルを削除しますか？", "删除此上下文包？", "이 번들을 삭제할까요?"),
                t.pick("This also disables its share ID. Clipboard history stays intact. This can't be undone.",
                    "共有 ID も無効になります。元の履歴は残ります。この操作は取り消せません。",
                    "共享 ID 也将失效。原始历史保留，删除操作无法撤销。", "공유 ID도 해제됩니다. 원본 기록은 남습니다. 이 작업은 취소할 수 없습니다.")),
            Confirmation::Discard => (t.pick("Discard unsaved changes?", "保存せずに閉じますか？", "放弃未保存的更改？", "저장하지 않고 닫을까요?"),
                t.pick("Esc returns to editing. Your saved and shared copies won't change.",
                    "Esc で編集に戻れます。保存済みの内容と共有中の内容は変わりません。",
                    "按 Esc 返回编辑。已保存和共享的内容不会改变。", "Esc로 편집을 계속합니다. 저장된 버전과 공유 버전은 바뀌지 않습니다.")),
        };
        let name = if library { self.selected_bundle().map(|b| b.name.as_str()).unwrap_or_default() } else { &self.draft.name };
        div().v_flex().flex_1().min_h_0().items_center().justify_center()
            .child(
                div()
                    .v_flex()
                    .w_full()
                    .max_w(px(480.0))
                    .p_5()
                    .gap_3()
                    .rounded_xl()
                    .bg(rgb(p.surface))
                    .border_1()
                    .border_color(crate::hex_alpha(p.danger(), 0.55))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icons::icon_glyph(icons::WARN, rgb(p.danger())))
                            .child(title),
                    )
                    .when(!name.is_empty(), |el| el.child(div().text_sm().font_weight(FontWeight::MEDIUM).max_w_full().truncate().child(line(name))))
                    .child(self.label(description)),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let footer = div().h_flex().flex_shrink_0().items_center().gap_2().min_w_0();
        let revoke = || self.key_btn("bundle-revoke", icons::LOCK, self.revoke_label(), Some("Ctrl+R"), crate::chrome::ButtonTone::Danger)
            .on_click(cx.listener(|this, _, w, cx| this.ask(Confirmation::Revoke, w, cx))).test_support();
        match self.screen {
            Screen::Library | Screen::Pick => {
                let generation = Arc::downgrade(&self.results_generation);
                let picker = matches!(self.screen, Screen::Pick);
                if picker && self.matches_added && !self.matches.is_empty() {
                    return footer.child(self.status(t.pick(
                        "All matches added. Change the search or press Esc to return.",
                        "検索結果はすべて追加済みです。検索語を変えるか Esc で戻れます。",
                        "匹配项已全部添加。请更改搜索内容或按 Esc 返回。",
                        "검색 결과를 모두 추가했습니다. 검색어를 바꾸거나 Esc로 돌아가세요.",
                    ), icons::CHECK).id("bundle-matches-added").test_support());
                }
                let selected = if picker { None } else { self.selected_bundle() };
                let enter = if matches!(self.screen, Screen::Library) {
                    t.pick("Open", "開く", "打开", "열기")
                } else { t.pick("Add & return", "追加して戻る", "添加并返回", "추가 후 돌아가기") };
                footer.when(selected.is_some(), |el| el.child(
                    self.key_btn("bundle-delete", icons::TRASH, self.delete_label(), Some("Ctrl+Shift+D"), crate::chrome::ButtonTone::Danger)
                        .on_click(cx.listener(|this, _, w, cx| this.ask(Confirmation::Delete, w, cx))).test_support()))
                    .when(selected.is_some_and(|b| b.share_id.is_some()), |el| el.child(revoke()))
                    .child(div().flex_1())
                    .when(self.result_count() > 0, |el| match self.cursor {
                        Some(i) => el.child(self.label(format!("↑↓ · {} / {}", i + 1, self.result_count())).truncate())
                            .when(picker, |el| {
                                let generation = generation.clone();
                                el.child(self.key_btn("bundle-add-more", icons::PLUS, t.pick(
                                    "Add & continue", "続けて追加",
                                    "继续添加", "계속 추가",
                                ), Some("Shift+Enter"), crate::chrome::ButtonTone::Secondary).on_click(cx.listener(move |this, _, w, cx| {
                                    if generation.strong_count() != 0 && this.cursor == Some(i) { this.add_more(w, cx); }
                                })).test_support())
                            })
                            .child(self.key_btn("bundle-choose", icons::CHECK, enter, Some("Enter"), crate::chrome::ButtonTone::Primary)
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if generation.strong_count() != 0 && this.cursor == Some(i) { this.choose(i, w, cx); }
                                })).test_support()),
                        None => el.child(self.label(t.pick("↑↓  Select an item", "↑↓  資料を選択", "↑↓  选择一项", "↑↓  항목 선택"))),
                    })
            }
            Screen::Edit => footer
                .when(self.draft.revision > 0, |el| {
                    el.child(
                        self.key_btn("bundle-edit-delete", icons::TRASH, self.delete_label(), Some("Ctrl+Shift+D"), crate::chrome::ButtonTone::Danger)
                            .on_click(cx.listener(|this, _, w, cx| this.ask(Confirmation::Delete, w, cx))),
                    )
                })
                .when(self.draft.revision == 0, |el| {
                    el.child(self.label(t.pick("Tab  Switch fields & items", "Tab  入力欄と資料を移動", "Tab  切换焦点", "Tab  항목 이동")).truncate())
                })
                .child(div().flex_1())
                .child(self.key_btn("bundle-save", icons::SAVE, t.pick("Save privately", "自分用に保存", "私密保存", "비공개 저장"), Some("Ctrl+S"), crate::chrome::ButtonTone::Primary)
                    .on_click(cx.listener(|this, _, w, cx| this.save(w, cx))).test_support())
                .child(self.key_btn("bundle-review", icons::EYE, t.pick("Review & share", "共有内容を確認", "预览共享", "공유 검토"), Some("Ctrl+Enter"), crate::chrome::ButtonTone::Secondary)
                    .on_click(cx.listener(|this, _, w, cx| this.review(w, cx)))),
            Screen::Shared(_) => footer.child(revoke()).child(div().flex_1())
                .child(self.label(t.pick("↑↓  Scroll", "↑↓  スクロール", "↑↓  滚动", "↑↓  스크롤")).truncate())
                .child(self.key_btn("bundle-copy-markdown", icons::COPY, t.pick(
                    "Copy Markdown", "Markdown をコピー",
                    "复制 Markdown", "Markdown 복사",
                ), Some("Ctrl+M"), crate::chrome::ButtonTone::Secondary).on_click(cx.listener(|this, _, _, cx| this.copy_markdown(cx))).test_support())
                .child(self.key_btn("bundle-copy-mcp", icons::COPY, t.pick(
                    "Copy MCP request", "MCP の依頼文をコピー",
                    "复制 MCP 请求", "MCP 요청 복사",
                ), Some("Enter"), crate::chrome::ButtonTone::Primary).on_click(cx.listener(|this, _, _, cx| this.copy_for_mcp(cx))).test_support()),
            Screen::Review(_) | Screen::Confirm { .. } => {
                let is_confirm = matches!(self.screen, Screen::Confirm { .. });
                let (label, glyph) = match self.screen {
                    Screen::Confirm { action: Confirmation::Delete, .. } => (self.delete_label(), icons::TRASH),
                    Screen::Confirm { action: Confirmation::Revoke, .. } => (self.revoke_label(), icons::LOCK),
                    Screen::Confirm { action: Confirmation::Discard, .. } => (t.discard_label(), icons::CLOSE),
                    _ => (t.pick("Save and share", "保存して共有", "保存并共享", "저장 후 공유"), icons::CHECK),
                };
                let footer = footer.when(!is_confirm, |el| el.child(
                    self.label(t.pick("↑↓  Scroll · Esc  Cancel", "↑↓  スクロール · Esc  共有をキャンセル", "↑↓  滚动 · Esc  取消", "↑↓  스크롤 · Esc  취소")).truncate()))
                    .child(div().flex_1());
                if !is_confirm {
                    let Some(ReviewCheck::Ready(locations)) = &self.review_check else { return footer };
                    if locations.any() {
                        let checked = Arc::downgrade(locations);
                        let label = t.pick("Share anyway", "警告を確認して共有", "仍然共享", "경고를 확인하고 공유");
                        return footer.child(self.key_btn("bundle-share-anyway", icons::WARN, label, Some("Ctrl+Alt+Enter"), crate::chrome::ButtonTone::Danger)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if checked.strong_count() != 0 { this.publish(true, w, cx); }
                            })).test_support());
                    }
                }
                let tone = if is_confirm {
                    crate::chrome::ButtonTone::Danger
                } else {
                    crate::chrome::ButtonTone::Primary
                };
                footer
                    .when(is_confirm, |el| {
                        el.child(
                            self.key_btn(
                                "bundle-confirm-cancel",
                                "",
                                t.cancel_btn(),
                                Some("Esc"),
                                crate::chrome::ButtonTone::Primary,
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.back(w, cx))),
                        )
                    })
                    .child(self.key_btn("bundle-confirm", glyph, label, Some("Ctrl+Shift+Enter"), tone)
                        .on_click(cx.listener(|this, _, w, cx| this.confirm(w, cx))).test_support())
            }
        }
    }
}

impl Render for BundleView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(viewer) = self.image_viewer(cx) {
            return viewer;
        }
        self.images.prepare(&self.screen, &self.draft, self.selected);
        let t = self.t;
        let p = &self.palette;
        let body = match &self.screen {
            Screen::Edit => self.editor(window, cx),
            Screen::Library | Screen::Pick => self.results(cx),
            Screen::Review(draft) => self.review_content(draft, cx),
            Screen::Shared(share) => self.share_content(share, cx),
            Screen::Confirm { action, library } => self.confirm_content(*action, *library),
        };
        let progress = (self.busy || self.preparing).then(|| t.working());
        let message = self.error.or(progress).or(self.notice);
        self.root(cx).v_flex().size_full().overflow_hidden().rounded_xl()
            .bg(rgb(p.background)).text_color(rgb(p.foreground)).text_sm()
            .p_4().gap_3()
            .child(self.header(cx))
            .child(body)
            .when(matches!(self.screen, Screen::Edit) && self.skipped.total() > 0, |el| el.child(
                self.status(self.skipped_notice(), icons::WARN).id("bundle-skipped").flex_shrink_0().test_support()))
            .when_some(message, |el, message| el.child(
                self.status(message, if self.error.is_some() { icons::WARN } else if progress.is_some() { icons::SYNC } else { icons::CHECK })
                    .id("bundle-message").test_support().flex_shrink_0()))
            .child(self.footer(cx))
    }
}
