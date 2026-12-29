mod modes;
mod overlay;
mod tabs;

use super::*;
pub(crate) use tabs::pin_label;

pub(crate) const CTRL_HOLD_HELP_DELAY: std::time::Duration = std::time::Duration::from_millis(850);

type Row = (std::borrow::Cow<'static, str>, &'static str);

struct TabKey {
    tab: CategoryTab,
    number: &'static str,
    initial: &'static str,
    label: &'static str,
}

struct Section {
    icon: &'static str,
    title: &'static str,
    rows: Vec<Row>,
}

pub(crate) struct Help {
    context: Section,
    note: Option<&'static str>,
    sections: Vec<Section>,
    tabs: Vec<TabKey>,
}

impl Help {
    pub(crate) fn new<K: Into<std::borrow::Cow<'static, str>>>(
        icon: &'static str,
        title: &'static str,
        rows: Vec<(K, &'static str)>,
    ) -> Self {
        let rows = rows.into_iter().map(|(k, l)| (k.into(), l)).collect();
        Self { context: Section { icon, title, rows }, note: None, sections: Vec::new(), tabs: Vec::new() }
    }

    pub(crate) fn section<K: Into<std::borrow::Cow<'static, str>>>(
        mut self,
        icon: &'static str,
        title: &'static str,
        rows: Vec<(K, &'static str)>,
    ) -> Self {
        if !rows.is_empty() {
            let rows = rows.into_iter().map(|(k, l)| (k.into(), l)).collect();
            self.sections.push(Section { icon, title, rows });
        }
        self
    }

    pub(crate) fn note(mut self, note: &'static str) -> Self {
        self.note = Some(note);
        self
    }

    #[cfg(test)]
    pub(super) fn title(&self) -> &'static str {
        self.context.title
    }

    #[cfg(test)]
    pub(super) fn rows(&self) -> impl Iterator<Item = (&str, &'static str)> + '_ {
        self.context
            .rows
            .iter()
            .chain(self.sections.iter().flat_map(|s| &s.rows))
            .map(|(k, l)| (k.as_ref(), *l))
            .chain(self.tabs.iter().flat_map(|t| [(t.number, t.label), (t.initial, t.label)]))
    }
}

impl KopipeWindow {
    fn handle_modifiers_changed(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = event.modifiers;
        let was_down = self.ctrl_pressed;
        self.ctrl_pressed = m.control;
        // Holding Alt shows the numbers and letters that go with it.
        cx.notify();
        if !m.control || m.alt || m.shift || m.platform || m.function {
            self.cancel_ctrl_hold(cx);
        } else if !was_down && !self.keybind_overlay_pinned {
            // A chord stays consumed until Ctrl itself is released, even if Shift lifts first.
            self.ctrl_used_combo = false;
            self.ctrl_hold_gen = self.ctrl_hold_gen.wrapping_add(1);
            let generation = self.ctrl_hold_gen;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CTRL_HOLD_HELP_DELAY).await;
                let _ = this.update(cx, |this, cx| {
                    if this.ctrl_pressed && this.shortcut_recorder.is_none() && !this.ctrl_used_combo && !this.app.one_hand_paste_armed && this.ctrl_hold_gen == generation {
                        this.keybind_overlay_open = true;
                        if let Some(st) = &mut this.onboarding {
                            st.mark_key_guide_opened();
                        }
                        this.help_scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if !popup::holds_shortcut(m) {
            self.keys_released_at.get_or_insert_with(std::time::Instant::now);
            if !m.shift {
                self.paste_cycled(window, cx);
            }
        }
    }

    pub(super) fn cancel_ctrl_hold(&mut self, cx: &mut Context<Self>) {
        self.ctrl_used_combo = true;
        self.ctrl_hold_gen = self.ctrl_hold_gen.wrapping_add(1);
        if self.keybind_overlay_open && !self.keybind_overlay_pinned {
            self.close_keybind_help(cx);
        }
    }

    pub(super) fn close_keybind_help(&mut self, cx: &mut Context<Self>) {
        self.keybind_overlay_open = false;
        self.keybind_overlay_pinned = false;
        cx.notify();
    }

    pub(super) fn toggle_keybind_overlay(&mut self, cx: &mut Context<Self>) {
        if self.keybind_overlay_open {
            self.close_keybind_help(cx);
        } else {
            self.keybind_overlay_open = true;
            self.keybind_overlay_pinned = true;
            if let Some(st) = &mut self.onboarding {
                st.mark_key_guide_opened();
            }
            self.help_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }
    }

    // Attach help to each root without enabling popup actions inside a modal dialog.
    pub(super) fn with_keybind_help(
        &mut self,
        root: Div,
        help: Option<Help>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(help) = &help
            && self.last_help_title != Some(help.context.title)
        {
            self.help_scroll.set_offset(point(px(0.), px(0.)));
            self.last_help_title = Some(help.context.title);
        }
        root.relative()
            .on_modifiers_changed(cx.listener(Self::handle_modifiers_changed))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.cancel_ctrl_hold(cx);
                // The held keys keep the usual Escape binding from matching.
                if event.keystroke.key == "escape" && std::mem::take(&mut this.app.one_hand_paste_armed) {
                    cx.stop_propagation();
                    this.close_popup(window, cx);
                }
            }))
            .when_some(help, |el, help| {
                el.capture_action(cx.listener(|this, _: &InputEscape, _, cx| {
                    this.close_keybind_help(cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &Quit, _, cx| {
                    this.close_keybind_help(cx);
                    cx.stop_propagation();
                }))
                .child(self.render_keybind_overlay(help, window, cx))
            })
    }
}
