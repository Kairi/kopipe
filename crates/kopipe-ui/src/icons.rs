use crate::CategoryTab;
use crate::command_palette::PaletteCommandId;
use crate::image_editor::ImageEditTool;
use crate::settings_view::SettingsSection;
use gpui_kit::*;
use kopipe_core::{ContentKind, ThemePalette};

/// Verified OpenMono Nerd Font (Nerd Fonts v3) icon glyphs.
/// Every constant here is visually verified and checked by unit tests against all four
/// embedded `OpenMonoNerd-*.ttf` weights so missing-glyph tofu can never appear.
pub const GRID: &str = "\u{F0570}"; // nf-md-view_grid
pub const CLIPBOARD: &str = "\u{F014C}"; // nf-md-clipboard_text
pub const PIN: &str = "\u{F0403}"; // nf-md-pin
pub const SNIPPET: &str = "\u{EB66}"; // nf-cod-symbol_snippet
pub const SPARKLE: &str = "\u{F0674}"; // nf-md-creation
pub const ROBOT: &str = "\u{F06A9}"; // nf-md-robot
pub const HISTORY: &str = "\u{F02DA}"; // nf-md-history
pub const TEXT_DOC: &str = "\u{F0219}"; // nf-md-file_document
pub const TEXT_DOC_OUTLINE: &str = "\u{F021A}"; // nf-md-file_document_outline
pub const CODE_TAGS: &str = "\u{F0174}"; // nf-md-code_tags
pub const IMAGE: &str = "\u{F02E9}"; // nf-md-image
pub const LINK: &str = "\u{F0339}"; // nf-md-link_variant
pub const FOLDER: &str = "\u{F024B}"; // nf-md-folder
pub const FILE: &str = "\u{F0214}"; // nf-md-file
pub const TERMINAL: &str = "\u{F489}"; // nf-oct-terminal
pub const PALETTE: &str = "\u{F03D8}"; // nf-md-palette
pub const EYEDROPPER: &str = "\u{F020A}"; // nf-md-eyedropper
pub const LOCK: &str = "\u{F033E}"; // nf-md-lock
pub const KEY: &str = "\u{F0306}"; // nf-md-key
pub const SHIELD_KEY: &str = "\u{F0BC4}"; // nf-md-shield_key
pub const SHIELD_OUTLINE: &str = "\u{F0499}"; // nf-md-shield_outline
pub const TRASH: &str = "\u{F0A7A}"; // nf-md-trash_can_outline
pub const DELETE_FOREVER: &str = "\u{F05E8}"; // nf-md-delete_forever

// Toolbar & window controls
pub const GLOBE: &str = "\u{F0AC}"; // nf-fa-globe
pub const WINDOW: &str = "\u{EB7F}"; // nf-cod-window
pub const EXPAND: &str = "\u{F004C}"; // nf-md-arrow_expand_all
pub const COLLAPSE: &str = "\u{F0044}"; // nf-md-arrow_collapse_all
pub const SPLIT_PANE: &str = "\u{EB56}"; // nf-cod-split_horizontal
pub const LIST_VIEW: &str = "\u{F0572}"; // nf-md-view_list
pub const OCR: &str = "\u{F113D}"; // nf-md-text_recognition
pub const COMMAND: &str = "\u{F0633}"; // nf-md-apple_keyboard_command
pub const KEYBOARD: &str = "\u{F030C}"; // nf-md-keyboard
pub const SETTINGS: &str = "\u{F0493}"; // nf-md-cog
pub const DOT_SOLID: &str = "\u{F111}"; // nf-fa-circle
pub const INCOGNITO: &str = "\u{F05F9}"; // nf-md-incognito
pub const PLUG_OFF: &str = "\u{F06A6}"; // nf-md-power_plug_off
pub const FLASH: &str = "\u{F0241}"; // nf-md-flash

// Actions & editors
pub const PENCIL: &str = "\u{F03EB}"; // nf-md-pencil
pub const FILE_EDIT: &str = "\u{F11E7}"; // nf-md-file_edit
pub const OPEN_EXTERNAL: &str = "\u{F03CC}"; // nf-md-open_in_new
pub const SAVE: &str = "\u{F0193}"; // nf-md-content_save
pub const GRIP: &str = "\u{F01DD}"; // nf-md-drag_vertical
pub const COPY: &str = "\u{F018F}"; // nf-md-content_copy
pub const PASTE: &str = "\u{F0192}"; // nf-md-content_paste
pub const READER: &str = "\u{F00BD}"; // nf-md-book_open_page_variant
pub const PACKAGE: &str = "\u{F03D7}"; // nf-md-package_variant
pub const EYE: &str = "\u{F0208}"; // nf-md-eye
pub const EYE_OFF: &str = "\u{F0209}"; // nf-md-eye_off
pub const RESTORE: &str = "\u{F099B}"; // nf-md-restore
pub const UNDO: &str = "\u{F054C}"; // nf-md-undo
pub const REDO: &str = "\u{F044E}"; // nf-md-redo
pub const BOOKMARK: &str = "\u{F00C0}"; // nf-md-bookmark
pub const SYNC: &str = "\u{F04E6}"; // nf-md-sync
pub const PLUS: &str = "\u{F0415}"; // nf-md-plus
pub const CHECK: &str = "\u{F012C}"; // nf-md-check
pub const CLOSE: &str = "\u{F0156}"; // nf-md-close
pub const WARN: &str = "\u{F0026}"; // nf-md-alert
pub const SEARCH: &str = "\u{F0349}"; // nf-md-magnify
pub const CHEVRON_UP: &str = "\u{F0143}"; // nf-md-chevron_up
pub const CHEVRON_DOWN: &str = "\u{F0140}"; // nf-md-chevron_down
pub const CROP: &str = "\u{F019E}"; // nf-md-crop
pub const MARKER: &str = "\u{F0652}"; // nf-md-marker
pub const MOSAIC: &str = "\u{F02C1}"; // nf-md-grid
pub const ARROW_TOP_RIGHT: &str = "\u{F005C}"; // nf-md-arrow_top_right
pub const CUT: &str = "\u{F0190}"; // nf-md-content_cut
pub const SINGLE_LINE: &str = "\u{F0374}"; // nf-md-minus
pub const CODE_JSON: &str = "\u{F0626}"; // nf-md-code_json
pub const QUOTE: &str = "\u{F027E}"; // nf-md-format_quote_close
pub const WRAP: &str = "\u{F05B6}"; // nf-md-wrap
pub const LINE_NUM: &str = "\u{F0423}"; // nf-md-pound
pub const FONT_SIZE: &str = "\u{F034}"; // nf-fa-text_height
pub const TUNE: &str = "\u{F062E}"; // nf-md-tune
pub const TRANSLATE: &str = "\u{F05CA}"; // nf-md-translate
pub const TAB: &str = "\u{F04E9}"; // nf-md-tab
pub const TOGGLE_ON: &str = "\u{F0521}"; // nf-md-toggle_switch
pub const TOGGLE_OFF: &str = "\u{F0522}"; // nf-md-toggle_switch_off
pub const COMPASS: &str = "\u{F018B}"; // nf-md-compass
pub const FILTER: &str = "\u{F0232}"; // nf-md-filter
pub const MULTI_SELECT: &str = "\u{F0135}"; // nf-md-checkbox_marked_outline

// File extension icons
pub const FILE_RUST: &str = "\u{E7A8}"; // nf-dev-rust
pub const FILE_TS: &str = "\u{E628}"; // nf-seti-typescript
pub const FILE_JS: &str = "\u{E781}"; // nf-dev-javascript
pub const FILE_PY: &str = "\u{E73C}"; // nf-dev-python
pub const FILE_GO: &str = "\u{E627}"; // nf-seti-go
pub const FILE_MD: &str = "\u{E73E}"; // nf-dev-markdown
pub const FILE_JSON: &str = "\u{E60B}"; // nf-seti-json
pub const FILE_CFG: &str = "\u{E615}"; // nf-seti-config
pub const FILE_HTML: &str = "\u{E736}"; // nf-dev-html5
pub const FILE_CSS: &str = "\u{E749}"; // nf-dev-css3
pub const FILE_SH: &str = "\u{E795}"; // nf-dev-terminal
pub const FILE_DB: &str = "\u{E706}"; // nf-dev-database
pub const FILE_PDF: &str = "\u{F1C1}"; // nf-fa-file_pdf_o
pub const FILE_ARCHIVE: &str = "\u{F1C6}"; // nf-fa-file_archive_o
pub const FILE_VIDEO: &str = "\u{F022B}"; // nf-md-file_video
pub const FILE_AUDIO: &str = "\u{F0223}"; // nf-md-file_music

pub fn icon_glyph(glyph: &'static str, color: Rgba) -> Div {
    div()
        .flex_shrink_0()
        .text_color(color)
        .child(glyph)
}

pub fn category_icon(tab: CategoryTab) -> &'static str {
    match tab {
        CategoryTab::All => GRID,
        CategoryTab::Later => BOOKMARK,
        CategoryTab::Pinned => PIN,
        CategoryTab::Snippets => SNIPPET,
        CategoryTab::Prompts => SPARKLE,
        CategoryTab::Timeline => HISTORY,
        CategoryTab::Text => TEXT_DOC_OUTLINE,
        CategoryTab::Images => IMAGE,
        CategoryTab::Links => LINK,
        CategoryTab::Files => FOLDER,
        CategoryTab::Shell => TERMINAL,
        CategoryTab::Colors => PALETTE,
        CategoryTab::Secrets => LOCK,
        CategoryTab::Trash => TRASH,
    }
}

pub fn category_icon_by_id(id: &str) -> &'static str {
    category_icon(CategoryTab::from_str_name(id))
}

pub fn content_kind_icon(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::Text => TEXT_DOC_OUTLINE,
        ContentKind::Code => CODE_TAGS,
        ContentKind::Url => LINK,
        ContentKind::Image => IMAGE,
        ContentKind::Color => PALETTE,
        ContentKind::File => FILE,
    }
}

pub fn content_kind_color(kind: ContentKind, palette: &ThemePalette) -> Rgba {
    let light = palette.is_light();
    match kind {
        ContentKind::Text => rgb(palette.muted),
        ContentKind::Code => rgb(if light { 0x0369A1 } else { 0x7DCFFF }),
        ContentKind::Url => rgb(palette.accent),
        ContentKind::Image => rgb(if light { 0x7E22CE } else { 0xBB9AF7 }),
        ContentKind::Color => rgb(if light { 0xBE123C } else { 0xF7768E }),
        ContentKind::File => rgb(if light { 0xB45309 } else { 0xE0AF68 }),
    }
}

pub fn file_icon(file_name: &str, is_image: bool, palette: &ThemePalette) -> (&'static str, Rgba) {
    let light = palette.is_light();
    let pick = |dark: u32, bright: u32| rgb(if light { bright } else { dark });
    if is_image {
        return (IMAGE, pick(0xBB9AF7, 0x7E22CE));
    }
    let ext = file_name
        .rsplit('.')
        .next()
        .filter(|e| *e != file_name)
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => (FILE_RUST, pick(0xF7768E, 0xBE123C)),
        "ts" | "tsx" | "mts" | "cts" => (FILE_TS, pick(0x7AA2F7, 0x1D4ED8)),
        "js" | "jsx" | "mjs" | "cjs" => (FILE_JS, pick(0xE0AF68, 0xB45309)),
        "py" | "pyi" => (FILE_PY, pick(0x9ECE6A, 0x15803D)),
        "go" => (FILE_GO, pick(0x7DCFFF, 0x0369A1)),
        "md" | "markdown" | "mdx" => (FILE_MD, pick(0x7AA2F7, 0x1D4ED8)),
        "json" | "jsonc" | "jsonl" => (FILE_JSON, pick(0xE0AF68, 0xB45309)),
        "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "env" => (FILE_CFG, pick(0x9ECE6A, 0x15803D)),
        "html" | "htm" | "xml" | "svg" => (FILE_HTML, pick(0xFF9E64, 0xC2410C)),
        "css" | "scss" | "sass" | "less" => (FILE_CSS, pick(0x7DCFFF, 0x0369A1)),
        "sh" | "bash" | "zsh" | "fish" | "ps1" => (FILE_SH, pick(0x34D399, 0x047857)),
        "sql" | "db" | "sqlite" | "sqlite3" => (FILE_DB, pick(0x7AA2F7, 0x1D4ED8)),
        "pdf" => (FILE_PDF, pick(0xF7768E, 0xBE123C)),
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" => {
            (FILE_ARCHIVE, pick(0xE0AF68, 0xB45309))
        }
        "mp4" | "mkv" | "webm" | "mov" | "avi" => (FILE_VIDEO, pick(0xBB9AF7, 0x7E22CE)),
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "opus" => (FILE_AUDIO, pick(0x7DCFFF, 0x0369A1)),
        "txt" | "log" | "csv" => (TEXT_DOC, rgb(palette.muted)),
        _ => (FILE, rgb(palette.muted)),
    }
}

pub fn settings_section_icon(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::Appearance => PALETTE,
        SettingsSection::TabsAndLayout => TAB,
        SettingsSection::Features => TUNE,
        SettingsSection::PrivacyAndSecrets => SHIELD_KEY,
        SettingsSection::AgentAndMcp => ROBOT,
        SettingsSection::HistoryAndPaste => HISTORY,
        SettingsSection::Sync => SYNC,
        SettingsSection::Keybindings => KEYBOARD,
    }
}

pub fn image_tool_icon(tool: ImageEditTool) -> &'static str {
    match tool {
        ImageEditTool::Crop => CROP,
        ImageEditTool::Highlight => MARKER,
        ImageEditTool::Mosaic => MOSAIC,
        ImageEditTool::Arrow => ARROW_TOP_RIGHT,
        ImageEditTool::Text => FONT_SIZE,
    }
}

pub fn palette_command_icon(id: PaletteCommandId) -> &'static str {
    match id {
        PaletteCommandId::OpenReaderView => READER,
        PaletteCommandId::PasteSelected | PaletteCommandId::PasteRichHtml | PaletteCommandId::PasteAsMarkdown => PASTE,
        PaletteCommandId::CopyOnlySelected => COPY,
        PaletteCommandId::TransformSelected(_) => SPARKLE,
        PaletteCommandId::SelectRow => MULTI_SELECT,
        PaletteCommandId::EditSelected => PENCIL,
        PaletteCommandId::OpenExternalEditor => FILE_EDIT,
        PaletteCommandId::SaveToFile => SAVE,
        PaletteCommandId::TogglePin => PIN,
        PaletteCommandId::DeleteSelected => TRASH,
        PaletteCommandId::OpenSelectedUrl => OPEN_EXTERNAL,
        PaletteCommandId::PreviewLink => EYE,
        PaletteCommandId::NewHistoryRecord => PLUS,
        PaletteCommandId::NewSnippet => SNIPPET,
        PaletteCommandId::NewSecret => LOCK,
        PaletteCommandId::CreateAgentBundle | PaletteCommandId::OpenBundles => PACKAGE,
        PaletteCommandId::PromotePrompt => SPARKLE,
        PaletteCommandId::GrabScreenText => OCR,
        PaletteCommandId::PickColor => EYEDROPPER,
        PaletteCommandId::ToggleDetail => EYE,
        PaletteCommandId::Folder(_) => FOLDER,
        PaletteCommandId::ToggleCompactMode => LIST_VIEW,
        PaletteCommandId::ToggleExpandPreview => EXPAND,
        PaletteCommandId::CycleScope => FILTER,
        PaletteCommandId::ToggleIncognito => INCOGNITO,
        PaletteCommandId::SyncNow => SYNC,
        PaletteCommandId::OpenSettings => SETTINGS,
        PaletteCommandId::OpenKeybindings => KEYBOARD,
        PaletteCommandId::OpenOnboarding => SPARKLE,
        PaletteCommandId::OpenKeyboardGuide => KEYBOARD,
        PaletteCommandId::SwitchTab(tab) => category_icon(tab),
        PaletteCommandId::SetLanguage(_) => TRANSLATE,
        PaletteCommandId::AdjustFontSize(_) | PaletteCommandId::ResetFontSize => FONT_SIZE,
        PaletteCommandId::SetWindowSize(_, _) => WINDOW,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const ALL_ICONS: &[(&str, &str)] = &[
        ("GRID", GRID),
        ("CLIPBOARD", CLIPBOARD),
        ("PIN", PIN),
        ("SNIPPET", SNIPPET),
        ("SPARKLE", SPARKLE),
        ("ROBOT", ROBOT),
        ("HISTORY", HISTORY),
        ("TEXT_DOC", TEXT_DOC),
        ("TEXT_DOC_OUTLINE", TEXT_DOC_OUTLINE),
        ("CODE_TAGS", CODE_TAGS),
        ("IMAGE", IMAGE),
        ("LINK", LINK),
        ("FOLDER", FOLDER),
        ("FILE", FILE),
        ("TERMINAL", TERMINAL),
        ("PALETTE", PALETTE),
        ("EYEDROPPER", EYEDROPPER),
        ("LOCK", LOCK),
        ("KEY", KEY),
        ("SHIELD_KEY", SHIELD_KEY),
        ("SHIELD_OUTLINE", SHIELD_OUTLINE),
        ("TRASH", TRASH),
        ("DELETE_FOREVER", DELETE_FOREVER),
        ("GLOBE", GLOBE),
        ("WINDOW", WINDOW),
        ("EXPAND", EXPAND),
        ("COLLAPSE", COLLAPSE),
        ("SPLIT_PANE", SPLIT_PANE),
        ("LIST_VIEW", LIST_VIEW),
        ("OCR", OCR),
        ("COMMAND", COMMAND),
        ("KEYBOARD", KEYBOARD),
        ("SETTINGS", SETTINGS),
        ("DOT_SOLID", DOT_SOLID),
        ("INCOGNITO", INCOGNITO),
        ("PLUG_OFF", PLUG_OFF),
        ("FLASH", FLASH),
        ("PENCIL", PENCIL),
        ("FILE_EDIT", FILE_EDIT),
        ("OPEN_EXTERNAL", OPEN_EXTERNAL),
        ("SAVE", SAVE),
        ("GRIP", GRIP),
        ("COPY", COPY),
        ("PASTE", PASTE),
        ("READER", READER),
        ("PACKAGE", PACKAGE),
        ("EYE", EYE),
        ("EYE_OFF", EYE_OFF),
        ("RESTORE", RESTORE),
        ("UNDO", UNDO),
        ("REDO", REDO),
        ("BOOKMARK", BOOKMARK),
        ("SYNC", SYNC),
        ("PLUS", PLUS),
        ("CHECK", CHECK),
        ("CLOSE", CLOSE),
        ("WARN", WARN),
        ("SEARCH", SEARCH),
        ("CHEVRON_UP", CHEVRON_UP),
        ("CHEVRON_DOWN", CHEVRON_DOWN),
        ("CROP", CROP),
        ("MARKER", MARKER),
        ("MOSAIC", MOSAIC),
        ("ARROW_TOP_RIGHT", ARROW_TOP_RIGHT),
        ("CUT", CUT),
        ("SINGLE_LINE", SINGLE_LINE),
        ("CODE_JSON", CODE_JSON),
        ("QUOTE", QUOTE),
        ("WRAP", WRAP),
        ("LINE_NUM", LINE_NUM),
        ("FONT_SIZE", FONT_SIZE),
        ("TUNE", TUNE),
        ("TRANSLATE", TRANSLATE),
        ("TAB", TAB),
        ("TOGGLE_ON", TOGGLE_ON),
        ("TOGGLE_OFF", TOGGLE_OFF),
        ("COMPASS", COMPASS),
        ("FILTER", FILTER),
        ("MULTI_SELECT", MULTI_SELECT),
        ("FILE_RUST", FILE_RUST),
        ("FILE_TS", FILE_TS),
        ("FILE_JS", FILE_JS),
        ("FILE_PY", FILE_PY),
        ("FILE_GO", FILE_GO),
        ("FILE_MD", FILE_MD),
        ("FILE_JSON", FILE_JSON),
        ("FILE_CFG", FILE_CFG),
        ("FILE_HTML", FILE_HTML),
        ("FILE_CSS", FILE_CSS),
        ("FILE_SH", FILE_SH),
        ("FILE_DB", FILE_DB),
        ("FILE_PDF", FILE_PDF),
        ("FILE_ARCHIVE", FILE_ARCHIVE),
        ("FILE_VIDEO", FILE_VIDEO),
        ("FILE_AUDIO", FILE_AUDIO),
    ];

    fn read_ttf_cmap(data: &[u8]) -> HashSet<u32> {
        let read_u16 = |off: usize| u16::from_be_bytes([data[off], data[off + 1]]);
        let read_u32 =
            |off: usize| u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);

        let num_tables = read_u16(4) as usize;
        let mut cmap_off = None;
        for i in 0..num_tables {
            let off = 12 + i * 16;
            if &data[off..off + 4] == b"cmap" {
                cmap_off = Some(read_u32(off + 8) as usize);
                break;
            }
        }
        let cmap_off = cmap_off.expect("TTF must contain cmap table");
        let num_sub = read_u16(cmap_off + 2) as usize;
        let mut cps = HashSet::new();
        for i in 0..num_sub {
            let soff = cmap_off + 4 + i * 8;
            let sub_off = read_u32(soff + 4) as usize;
            let abs = cmap_off + sub_off;
            let fmt = read_u16(abs);
            if fmt == 4 {
                let seg_count = (read_u16(abs + 6) / 2) as usize;
                let end_base = abs + 14;
                let start_base = end_base + seg_count * 2 + 2;
                for s in 0..seg_count {
                    let end = read_u16(end_base + s * 2);
                    let start = read_u16(start_base + s * 2);
                    if start != 0xFFFF {
                        for c in start..=end {
                            cps.insert(c as u32);
                        }
                    }
                }
            } else if fmt == 12 {
                let n_groups = read_u32(abs + 12) as usize;
                for g in 0..n_groups {
                    let goff = abs + 16 + g * 12;
                    let start = read_u32(goff);
                    let end = read_u32(goff + 4);
                    for c in start..=end {
                        cps.insert(c);
                    }
                }
            }
        }
        cps
    }

    #[::core::prelude::v1::test]
    fn all_defined_icons_exist_in_all_embedded_openmono_nerd_weights() {
        let weight_names = ["Regular", "Medium", "SemiBold", "Bold"];

        for (weight_name, bytes) in weight_names
            .iter()
            .zip(crate::EMBEDDED_FONTS.iter().take(4))
        {
            let cmap = read_ttf_cmap(bytes);
            for (icon_name, glyph) in ALL_ICONS {
                let mut chars = glyph.chars();
                let cp = chars
                    .next()
                    .expect("icon glyph must have one char") as u32;
                assert!(
                    chars.next().is_none(),
                    "icon {icon_name} must be a single Unicode scalar"
                );
                assert!(
                    cmap.contains(&cp),
                    "icon {icon_name} (U+{cp:05X}) missing from OpenMonoNerd-{weight_name}.ttf"
                );
            }
        }
    }
}
