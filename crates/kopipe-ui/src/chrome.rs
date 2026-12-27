use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonTone {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// Shared keycap badge used across footers, buttons, tabs, palette, and help overlays.
pub(crate) fn kbd_chip(key: &str, on_primary: bool, palette: &ThemePalette) -> Div {
    let (bg, border, fg) = if on_primary {
        (
            hex_alpha(palette.background, 0.16),
            hex_alpha(palette.background, 0.42),
            rgb(palette.background),
        )
    } else {
        (
            hex_alpha(palette.background, if palette.is_light() { 0.85 } else { 0.65 }),
            hex_alpha(palette.border, 0.95),
            rgb(palette.foreground),
        )
    };
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_1p5()
        .py(px(1.0))
        .rounded_sm()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(key.to_string())
}

pub(crate) fn button(
    id: &'static str,
    icon: &'static str,
    label: &str,
    key: Option<&str>,
    tone: ButtonTone,
    palette: &ThemePalette,
) -> Stateful<Div> {
    let danger = palette.danger();
    let (bg, border, fg, hover_bg, active_bg) = match tone {
        ButtonTone::Primary => (
            rgb(palette.accent),
            rgb(palette.accent),
            rgb(palette.background),
            hex_alpha(palette.accent, 0.88),
            hex_alpha(palette.accent, 0.74),
        ),
        ButtonTone::Secondary => (
            hex_alpha(palette.surface, if palette.is_light() { 0.95 } else { 0.85 }),
            hex_alpha(palette.border, 0.85),
            rgb(palette.foreground),
            hex_alpha(palette.selection_bg, 0.72),
            hex_alpha(palette.selection_bg, 0.95),
        ),
        ButtonTone::Ghost => (
            transparent_black().into(),
            transparent_black().into(),
            rgb(palette.muted),
            hex_alpha(palette.selection_bg, 0.55),
            hex_alpha(palette.selection_bg, 0.82),
        ),
        ButtonTone::Danger => (
            hex_alpha(danger, 0.14),
            hex_alpha(danger, 0.55),
            rgb(danger),
            hex_alpha(danger, 0.25),
            hex_alpha(danger, 0.36),
        ),
    };
    let on_primary = tone == ButtonTone::Primary;
    let ghost_hover_fg = rgb(palette.foreground);
    let is_ghost = tone == ButtonTone::Ghost;
    div()
        .id(id)
        .h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_1p5()
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(bg)
        .border_1()
        .border_color(border)
        .hover(move |s| {
            let s = s.bg(hover_bg);
            if is_ghost { s.text_color(ghost_hover_fg) } else { s }
        })
        .active(move |s| s.bg(active_bg))
        .text_color(fg)
        .cursor_pointer()
        .when(!icon.is_empty(), |el| el.child(icons::icon_glyph(icon, fg)))
        .when(!label.is_empty(), |el| el.child(label.to_string()))
        .when_some(key, |el, k| el.child(kbd_chip(k, on_primary, palette)))
}

pub(crate) fn modal_backdrop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .absolute()
        .inset_0()
        .p_4()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x0000009E))
}

pub(crate) fn modal_card(id: &'static str, palette: &ThemePalette, accent_border: bool) -> Stateful<Div> {
    div()
        .id(id)
        .v_flex()
        .w_full()
        .max_w(px(520.0))
        .p_4()
        .gap_3()
        .rounded_xl()
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(if accent_border { palette.accent } else { palette.border }))
        .shadow_lg()
        .text_color(rgb(palette.foreground))
        .on_click(|_, _, cx| cx.stop_propagation())
}
