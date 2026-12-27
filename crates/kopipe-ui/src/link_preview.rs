//! What a copied link points to. The daemon reads ordinary pages in advance.
//! It leaves out links whose address looks like a sign-in or an unsubscribe
//! request, because opening one can act on it. Ctrl+I loads those on request.
use crate::*;

/// The site a browser would contact, and the rest of the address in readable form.
fn address(url: &str) -> (&str, String) {
    let raw = url.split_once("://").map_or(url, |(_, rest)| rest);
    let (authority, path) = raw.split_at(raw.find(['/', '?', '#', '\\']).unwrap_or(raw.len()));
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let hex = |i: usize| tail.get(i).and_then(|b| (*b as char).to_digit(16));
        if byte == b'%' && let (Some(high), Some(low)) = (hex(0), hex(1)) {
            bytes.push((high * 16 + low) as u8);
            rest = &tail[2..];
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    let readable = String::from_utf8(bytes)
        .ok()
        .filter(|s| !s.chars().any(char::is_control))
        .unwrap_or_else(|| path.to_owned());
    (host, readable.chars().take(300).collect())
}

impl KopipeWindow {
    pub(crate) fn selected_link(&self) -> Option<&HistoryItem> {
        if !matches!(self.right_mode, RightPaneMode::Preview) || self.settings_open {
            return None;
        }
        let rows = self.app.visible_rows();
        match self.app.row(&rows, self.app.selected_idx.min(rows.len().saturating_sub(1)))? {
            kopipe_app::Row::Clip(item) if item.kind == ContentKind::Url && item.text_content.is_some() => Some(item),
            _ => None,
        }
    }

    pub(crate) fn preview_link(&mut self, _: &PreviewLink, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_browsing() {
            return;
        }
        let Some((id, url)) = self.selected_link().and_then(|item| Some((item.id, item.text_content.clone()?))) else {
            return;
        };
        self.compact_mode = false;
        self.simple = false;
        self.load_page(id, url, cx);
        cx.notify();
    }

    fn load_page(&mut self, id: Ulid, url: String, cx: &mut Context<Self>) {
        if self.loading_pages.contains(&id) {
            return;
        }
        self.loading_pages.push(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let page = cx.background_executor().spawn(async move { backend::load_page(id, &url) }).await;
            let _ = this.update(cx, |this, cx| {
                this.loading_pages.retain(|loading| *loading != id);
                match page {
                    Some(item) => this.update_details(&item, cx),
                    None => this.show_toast(this.l10n().pick(
                        "No page information available", "ページ情報を取得できませんでした",
                        "无法获取网页信息", "페이지 정보를 가져올 수 없습니다",
                    ), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn link_card(&self, item: &HistoryItem, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let id = item.id;
        let url = item.text_content.clone().unwrap_or_default();
        let (host, path) = address(url.trim());
        let host = host.to_owned();
        let page = item.link.as_ref().filter(|page| !page.is_empty());
        let loading = self.loading_pages.contains(&id);
        let picture = page
            .and_then(|page| Some(self.blob_path_for(page.image.as_deref()?)))
            .filter(|path| path.is_file());
        // With a selection, the key opens its links instead of this one.
        let open_key = self.selection().is_empty().then_some("Ctrl+O");
        // Leave room for the address below the card.
        let short = compact || self.view_size().1 < self.preview_font_size * 38.;
        let button = |icon, label: &'static str, key: Option<&'static str>, primary, id| {
            let tone = if primary { chrome::ButtonTone::Primary } else { chrome::ButtonTone::Secondary };
            let (shown_label, shown_key) = if compact {
                ("", key)
            } else {
                (label, key)
            };
            chrome::button(id, icon, shown_label, shown_key, tone, palette)
                .text_xs()
                .test_support()
                .when(compact, |el| el.px_1p5().tooltip(make_tooltip(label)))
        };
        div()
            .id("link-card")
            .test_support()
            .v_flex()
            .flex_shrink_0()
            .gap_1()
            .p_3()
            .when(compact, |el| el.p_2())
            .rounded_md()
            .bg(self.inner_alpha())
            .border_1()
            .border_color(rgb(palette.border))
            .when_some(picture, |el, path| {
                el.child(
                    img(path)
                        .w_full()
                        .h(px(if short { 72. } else { 140. }))
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when_some(page.and_then(|page| page.title.clone()), |el, title| {
                el.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(title))
            })
            .when_some(page.and_then(|page| page.description.clone()), |el, text| {
                el.child(div().text_xs().text_color(rgb(palette.muted)).line_clamp(if compact { 1 } else { 3 }).child(text))
            })
            .child(
                div()
                    .h_flex()
                    .when(!compact, |el| el.flex_wrap())
                    .items_center()
                    .gap_2()
                    .child(icons::icon_glyph(icons::LINK, rgb(palette.accent)))
                    .child(
                        div().flex_1().min_w(rems(4.)).truncate()
                            .when(page.is_none(), |el| el.text_base())
                            .when(page.is_some(), |el| el.text_xs())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.accent))
                            .child(host),
                    )
                    .when(loading, |el| {
                        el.child(div().flex_shrink_0().text_xs().text_color(rgb(palette.muted)).child(
                            t.pick("Loading…", "読み込み中…", "加载中…", "불러오는 중…"),
                        ))
                    })
                    .when(page.is_none() && !loading, |el| {
                        el.child(
                            button(icons::EYE, t.preview_link(), Some("Ctrl+I"), false, "preview-link")
                                .on_click(cx.listener(move |this, _, _, cx| this.load_page(id, url.clone(), cx))),
                        )
                    })
                    .child(
                        button(icons::OPEN_EXTERNAL, t.open_in_browser(), open_key, true, "open-link")
                            .on_click(cx.listener(|this, _, _, cx| this.open_links(&this.app.shown_row(), cx))),
                    ),
            )
            .when(page.is_none() && path.len() > 1, |el| {
                el.child(div().text_xs().text_color(rgb(palette.muted)).truncate().child(path))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn names_the_site_that_opens_and_decodes_the_path() {
        assert_eq!(address("https://ja.wikipedia.org/wiki/%E6%97%A5%E6%9C%AC"), ("ja.wikipedia.org", "/wiki/日本".into()));
        assert_eq!(address("https://bank.example@evil.example/x").0, "evil.example");
        assert_eq!(address("https://evil.example\\@bank.example/").0, "evil.example");
        assert_eq!(address("http://e.org:80?q=100%&r=%0A%zz"), ("e.org:80", "?q=100%&r=%0A%zz".into()));
        assert_eq!(address("https://e.org"), ("e.org", String::new()));
    }
}
