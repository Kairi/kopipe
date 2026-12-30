use super::*;

const COLUMNS: usize = 7;
const POSITIONS: [(&str, &str); COLUMNS * 2] = [
    ("ctrl-1", "Ctrl+1"),
    ("ctrl-2", "Ctrl+2"),
    ("ctrl-3", "Ctrl+3"),
    ("ctrl-4", "Ctrl+4"),
    ("ctrl-5", "Ctrl+5"),
    ("ctrl-6", "Ctrl+6"),
    ("ctrl-7", "Ctrl+7"),
    ("ctrl-shift-1", "Ctrl+Shift+1"),
    ("ctrl-shift-2", "Ctrl+Shift+2"),
    ("ctrl-shift-3", "Ctrl+Shift+3"),
    ("ctrl-shift-4", "Ctrl+Shift+4"),
    ("ctrl-shift-5", "Ctrl+Shift+5"),
    ("ctrl-shift-6", "Ctrl+Shift+6"),
    ("ctrl-shift-7", "Ctrl+Shift+7"),
];

// GPUI can report a shifted number as its symbol with Shift cleared.
// Resolve the layout when the key is pressed, since it can change while the popup is open.
const SHIFTED_US: [&str; COLUMNS] = ["ctrl-!", "ctrl-@", "ctrl-#", "ctrl-$", "ctrl-%", "ctrl-^", "ctrl-&"];
const SHIFTED_JIS: [&str; COLUMNS] = ["ctrl-!", "ctrl-\"", "ctrl-#", "ctrl-$", "ctrl-%", "ctrl-&", "ctrl-'"];

#[derive(Clone, Copy, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = kopipe, no_json)]
pub(super) enum JumpTab {
    Position(usize),
    Named(CategoryTab),
    Shifted(&'static str),
}

pub(super) fn bind_keys(cx: &mut App) {
    let popup = Some("KopipePopup");
    cx.bind_keys(
        POSITIONS
            .into_iter()
            .enumerate()
            .map(|(index, (key, _))| KeyBinding::new(key, JumpTab::Position(index), popup)),
    );
    let symbols = SHIFTED_US
        .into_iter()
        .chain(SHIFTED_JIS.into_iter().filter(|k| !SHIFTED_US.contains(k)));
    cx.bind_keys(symbols.map(|key| KeyBinding::new(key, JumpTab::Shifted(key), popup)));
    cx.bind_keys(
        CategoryTab::ALL
            .map(|tab| KeyBinding::new(tab.mnemonic().0, JumpTab::Named(tab), Some("KopipeSearchInput > Input"))),
    );
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-l", JumpTab::Named(CategoryTab::Later), popup),
        KeyBinding::new("ctrl-8", JumpTab::Position(7), Some("KopipeSettings")),
        KeyBinding::new("ctrl-8", JumpTab::Position(7), Some("KopipeSettingsSearch > Input")),
    ]);
}

impl KopipeWindow {
    pub(super) fn tabs_with_shortcuts(&self) -> impl ExactSizeIterator<Item = (CategoryTab, &'static str)> {
        self.app.visible_tabs().into_iter().zip(POSITIONS.map(|(_, label)| label))
    }

    pub(super) fn jump_to_tab(&mut self, jump: &JumpTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            if let JumpTab::Position(index) = *jump
                && let Some(&section) = settings_view::SettingsSection::ALL.get(index)
            {
                self.settings_clear_search(window, cx);
                self.settings_select_section(section, cx);
                let focus = self.settings_focus.clone();
                window.focus(&focus, cx);
            }
            return;
        }
        if self.is_covered() {
            return;
        }
        let index = match *jump {
            JumpTab::Named(tab) => return self.switch_to_tab(tab, window, cx),
            JumpTab::Position(index) => index,
            JumpTab::Shifted(key) => {
                let layout = cx.keyboard_layout().id();
                let row = if layout.contains("Japanese") || layout.contains("JIS") {
                    SHIFTED_JIS
                } else {
                    SHIFTED_US
                };
                let Some(column) = row.iter().position(|s| *s == key) else {
                    return;
                };
                COLUMNS + column
            }
        };
        if let Some(&tab) = self.app.visible_tabs().get(index) {
            self.switch_to_tab(tab, window, cx);
        }
    }

    pub(super) fn category_tabs(&self, width: f32, alt_held: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.l10n();
        let p = &self.palette;
        let width_rem = width / self.preview_font_size;
        let icons = width_rem >= 58.;
        let hints = width_rem >= 55.;
        let font_size = (self.preview_font_size * 0.75).min(width / 56.);
        let hover = hex_alpha(p.selection_bg, 0.60);
        let active_press = hex_alpha(p.selection_bg, 0.88);
        div()
            .id("category-tabs")
            .test_support()
            .w_full()
            .flex_shrink_0()
            .grid()
            .grid_cols(COLUMNS as u16)
            .gap_1()
            .text_size(px(font_size))
            .children(self.tabs_with_shortcuts().map(|(tab, number)| {
                let active = self.app.category == tab;
                let label = t.tab_label(tab.as_str());
                let alt = tab.mnemonic().1;
                let count = self.app.tab_item_count(tab);
                let empty_loaded = !active
                    && count == 0
                    && match tab {
                        CategoryTab::Files => self.app.files_loaded,
                        CategoryTab::Shell => self.app.shell_loaded,
                        CategoryTab::Secrets => self.app.secrets_loaded,
                        CategoryTab::Trash => matches!(self.app.trash_load, kopipe_app::Load::Ready),
                        _ => self.app.history_loaded,
                    };
                let fg = rgb(if active { p.background } else { p.muted });
                let hover_fg = rgb(p.foreground);
                div()
                    .id(("cat-tab", tab as usize))
                    .test_support()
                    .h_flex()
                    .min_w_0()
                    .items_center()
                    .whitespace_nowrap()
                    .gap_1()
                    .py_1()
                    .when_else(
                        hints,
                        |el| el.px_1().when(icons, |el| el.px_2()),
                        |el| el.justify_center(),
                    )
                    .rounded_md()
                    .when(active, |el| el.bg(rgb(p.accent)).font_weight(FontWeight::SEMIBOLD))
                    .when(!active, |el| {
                        el.when(empty_loaded, |el| el.opacity(0.65))
                            .hover(move |s| s.bg(hover).text_color(hover_fg).opacity(1.0))
                            .active(move |s| s.bg(active_press))
                    })
                    .text_color(fg)
                    .cursor_pointer()
                    .tooltip(move |window, cx| {
                        let english = tab.english_label();
                        let text = if label == english {
                            format!("{label}   {number}   {alt}")
                        } else {
                            format!("{label} ({english})   {number}   {alt}")
                        };
                        gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.switch_to_tab(tab, window, cx)))
                    .when(icons, |el| {
                        el.child(icons::icon_glyph(icons::category_icon(tab), fg))
                    })
                    .child(div().truncate().child(label))
                    .when(hints, |el| {
                        el.child(div().flex_1()).child(
                            chrome::kbd_chip(alt.trim_start_matches("Alt+"), active, p)
                                .px_1()
                                // Kept in the layout, so that the names stay in place when Alt goes down.
                                .when(!alt_held, |el| el.opacity(0.))
                                .id(("tab-initial", tab as usize))
                                .test_support(),
                        )
                    })
            }))
    }
}
