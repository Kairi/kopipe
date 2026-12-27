use gpui_kit::*;
use kopipe_core::{KopipeMatcher, ThemePalette};
use std::ops::Range;

/// Find non-overlapping, sorted byte ranges in `text` matching any query term,
/// including CJK romanized search (e.g. `sosite` -> `そして`, `kurippu` -> `クリップ`,
/// `nihongo` -> `日本語`) and reverse IME-on matching.
#[cfg(test)]
pub fn find_query_match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    query_ranges(text, query, true)
}

pub(super) fn query_ranges(text: &str, query: &str, romaji: bool) -> Vec<Range<usize>> {
    let trimmed = query.trim();
    if trimmed.is_empty() || text.is_empty() {
        return Vec::new();
    }
    KopipeMatcher::with_romaji(trimmed, romaji).find_match_ranges(text)
}

pub fn match_literal(
    text: String,
    query: &str,
    palette: &ThemePalette,
    selected: bool,
) -> AnyElement {
    match_text(text, query, palette, false, selected)
}

pub fn match_text(
    text: String,
    query: &str,
    palette: &ThemePalette,
    romaji: bool,
    selected: bool,
) -> AnyElement {
    let ranges = query_ranges(&text, query, romaji);
    if ranges.is_empty() {
        return text.into_any_element();
    }
    let style = if selected {
        HighlightStyle {
            color: Some(rgb(palette.background).into()),
            background_color: Some(rgb(palette.accent).into()),
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        }
    } else {
        HighlightStyle {
            color: Some(rgb(palette.accent).into()),
            background_color: Some(
                crate::hex_alpha(palette.accent, if palette.is_light() { 0.16 } else { 0.22 }).into(),
            ),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        }
    };
    let highlights: Vec<(Range<usize>, HighlightStyle)> =
        ranges.into_iter().map(|r| (r, style)).collect();
    StyledText::new(text)
        .with_highlights(highlights)
        .into_any_element()
}

/// Lightweight, cross-language syntax highlighter for code, JSON, SQL, and shell commands.
/// Produces sorted, non-overlapping `(Range<usize>, HighlightStyle)` spans on char boundaries.
pub fn syntax_highlights(text: &str, palette: &ThemePalette) -> Vec<(Range<usize>, HighlightStyle)> {
    if text.is_empty() {
        return Vec::new();
    }

    let light = palette.is_light();
    let comment_style = HighlightStyle {
        color: Some(rgb(palette.muted).into()),
        font_style: Some(FontStyle::Italic),
        ..HighlightStyle::default()
    };
    let string_style = HighlightStyle {
        color: Some(rgb(if light { 0x166534 } else { 0x9ECE6A }).into()),
        ..HighlightStyle::default()
    };
    let key_style = HighlightStyle {
        color: Some(rgb(if light { 0x0369A1 } else { 0x7DCFFF }).into()),
        ..HighlightStyle::default()
    };
    let keyword_style = HighlightStyle {
        color: Some(rgb(if light { 0x7E22CE } else { 0xBB9AF7 }).into()),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    let number_style = HighlightStyle {
        color: Some(rgb(if light { 0xC2410C } else { 0xFF9E64 }).into()),
        ..HighlightStyle::default()
    };

    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();

    while i < len {
        let b = bytes[i];

        // Line comments: //, -- (SQL), # (Shell/Python/YAML/TOML)
        let is_slash_comment = b == b'/' && i + 1 < len && bytes[i + 1] == b'/';
        let is_dash_comment = b == b'-'
            && i + 1 < len
            && bytes[i + 1] == b'-'
            && (i + 2 == len || bytes[i + 2].is_ascii_whitespace());
        let is_hash_comment = b == b'#'
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
            && !(i + 1 < len && bytes[i + 1] == b'[');
        if is_slash_comment || is_dash_comment || is_hash_comment {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            out.push((start..i, comment_style));
            continue;
        }

        // Block comments: /* ... */
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            out.push((start..i, comment_style));
            continue;
        }

        // Quoted strings: "...", '...', `...`
        if b == b'"' || b == b'\'' || b == b'`' {
            let quote = b;
            let start = i;
            i += 1;
            let mut closed = false;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    closed = true;
                    break;
                }
                if bytes[i] == b'\n' && quote != b'`' {
                    break;
                }
                i += 1;
            }
            // Advance to next UTF-8 boundary if needed.
            while i < len && !text.is_char_boundary(i) {
                i += 1;
            }
            if closed {
                // Distinguish JSON/object keys ("key":) from string values.
                let mut look = i;
                while look < len && (bytes[look] == b' ' || bytes[look] == b'\t') {
                    look += 1;
                }
                let style = if quote == b'"' && look < len && bytes[look] == b':' {
                    key_style
                } else {
                    string_style
                };
                out.push((start..i, style));
            }
            continue;
        }

        // Identifiers & keywords
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &text[start..i];
            if is_literal_keyword(word) {
                out.push((start..i, number_style));
            } else if is_code_keyword(word) {
                out.push((start..i, keyword_style));
            }
            continue;
        }

        // Numbers (decimal & hex)
        if b.is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let start = i;
            if b == b'0' && i + 1 < len && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X') {
                i += 2;
                while i < len && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
                    i += 1;
                }
            } else {
                while i < len
                    && (bytes[i].is_ascii_digit() || bytes[i] == b'.' || bytes[i] == b'_')
                {
                    i += 1;
                }
            }
            out.push((start..i, number_style));
            continue;
        }

        // Advance one UTF-8 char
        let ch_len = text[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        i += ch_len;
    }

    out
}

/// Combine optional syntax highlights with higher-priority search-match highlights,
/// guaranteeing sorted, non-overlapping UTF-8 char boundary spans for `StyledText`.
pub fn styled_text_with_romaji(
    text: String,
    syntax: bool,
    search_query: &str,
    palette: &ThemePalette,
    romaji: bool,
) -> AnyElement {
    let match_ranges = query_ranges(&text, search_query, romaji);
    styled_text_with_ranges(text.into(), syntax, palette, &match_ranges)
}

pub(super) fn styled_text_with_ranges(
    text: SharedString,
    syntax: bool,
    palette: &ThemePalette,
    match_ranges: &[Range<usize>],
) -> AnyElement {
    let base = if syntax {
        syntax_highlights(&text, palette)
    } else {
        Vec::new()
    };
    if base.is_empty() && match_ranges.is_empty() {
        return text.into_any_element();
    }

    let search_style = HighlightStyle {
        color: Some(rgb(palette.background).into()),
        background_color: Some(rgb(palette.accent).into()),
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };

    let merged = overlay_highlights(base, match_ranges, search_style);
    if merged.is_empty() {
        text.into_any_element()
    } else {
        StyledText::new(text)
            .with_highlights(merged)
            .into_any_element()
    }
}

/// Overlay priority `overrides` ranges on top of sorted non-overlapping `base` highlights.
fn overlay_highlights(
    base: Vec<(Range<usize>, HighlightStyle)>,
    overrides: &[Range<usize>],
    override_style: HighlightStyle,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if overrides.is_empty() {
        return base;
    }
    let mut result: Vec<(Range<usize>, HighlightStyle)> = Vec::with_capacity(base.len() + overrides.len());

    // Trim or split base spans against each override range.
    for (span, style) in base {
        let mut cursor = span.start;
        for ov in overrides {
            if ov.end <= cursor {
                continue;
            }
            if ov.start >= span.end {
                break;
            }
            if ov.start > cursor {
                result.push((cursor..ov.start.min(span.end), style));
            }
            cursor = cursor.max(ov.end);
            if cursor >= span.end {
                break;
            }
        }
        if cursor < span.end {
            result.push((cursor..span.end, style));
        }
    }

    for ov in overrides {
        if ov.start < ov.end {
            result.push((ov.clone(), override_style));
        }
    }

    result.sort_by_key(|(r, _)| (r.start, r.end));
    result
}

/// Heuristic: decide if a plain text snippet looks like structured code / JSON / SQL / shell.
pub fn looks_like_code(text: &str) -> bool {
    let trimmed = text.trim();
    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        return trimmed.contains(':') || trimmed.contains('"');
    }
    trimmed.lines().take(8).any(|l| {
        let t = l.trim_start();
        t.starts_with("fn ")
            || t.starts_with("pub fn ")
            || t.starts_with("pub struct ")
            || t.starts_with("pub enum ")
            || t.starts_with("struct ")
            || t.starts_with("enum ")
            || t.starts_with("impl ")
            || t.starts_with("use ")
            || t.starts_with("let ")
            || t.starts_with("import ")
            || t.starts_with("export ")
            || t.starts_with("from ")
            || t.starts_with("const ")
            || t.starts_with("function ")
            || t.starts_with("func ")
            || t.starts_with("package ")
            || t.starts_with("def ")
            || t.starts_with("class ")
            || t.starts_with("SELECT ")
            || t.starts_with("INSERT ")
            || t.starts_with("UPDATE ")
            || t.starts_with("DELETE ")
            || t.starts_with("CREATE ")
            || t.starts_with("#!/")
    })
}

fn is_literal_keyword(word: &str) -> bool {
    matches!(
        word,
        "true" | "false" | "null" | "None" | "Some" | "Ok" | "Err" | "True" | "False" | "nil"
            | "undefined" | "self" | "Self" | "this"
    )
}

fn is_code_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "let"
            | "mut"
            | "pub"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "use"
            | "mod"
            | "match"
            | "if"
            | "else"
            | "for"
            | "while"
            | "loop"
            | "return"
            | "async"
            | "await"
            | "where"
            | "const"
            | "static"
            | "type"
            | "function"
            | "var"
            | "import"
            | "export"
            | "from"
            | "default"
            | "class"
            | "interface"
            | "def"
            | "elif"
            | "with"
            | "as"
            | "in"
            | "not"
            | "and"
            | "or"
            | "try"
            | "except"
            | "finally"
            | "raise"
            | "func"
            | "package"
            | "defer"
            | "go"
            | "chan"
            | "SELECT"
            | "FROM"
            | "WHERE"
            | "INSERT"
            | "INTO"
            | "UPDATE"
            | "DELETE"
            | "CREATE"
            | "TABLE"
            | "JOIN"
            | "LEFT"
            | "INNER"
            | "GROUP"
            | "ORDER"
            | "BY"
            | "LIMIT"
            | "VALUES"
            | "SET"
            | "sudo"
            | "echo"
            | "grep"
            | "rg"
            | "git"
            | "cargo"
            | "docker"
            | "kubectl"
            | "curl"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn finds_case_insensitive_and_cjk_search_matches_ignoring_filters() {
        let ranges = find_query_match_ranges(
            "Hello 日本語クリップボード world",
            "app:firefox hello クリップ",
        );
        assert_eq!(ranges.len(), 2);
        assert_eq!(&"Hello 日本語クリップボード world"[ranges[0].clone()], "Hello");
        assert_eq!(&"Hello 日本語クリップボード world"[ranges[1].clone()], "クリップ");

        assert!(query_ranges("検索", "kensaku", false).is_empty());
        assert_eq!(query_ranges("検索", "kensaku", true), vec![0..6]);
        assert!(query_ranges("保存", "ほぞん", false).is_empty());
        assert_eq!(query_ranges("保存", "ほぞん", true), vec![0..6]);
        let yomi_ranges = find_query_match_ranges("写真を保存する", "ほぞん");
        assert_eq!(yomi_ranges.len(), 1);
        assert_eq!(&"写真を保存する"[yomi_ranges[0].clone()], "保存");
        let kana_ranges = find_query_match_ranges("あれから、そして次へ", "sosite");
        assert_eq!(kana_ranges.len(), 1);
        assert_eq!(&"あれから、そして次へ"[kana_ranges[0].clone()], "そして");
    }

    #[::core::prelude::v1::test]
    fn syntax_and_search_overlay_remains_sorted_and_non_overlapping() {
        let palette = ThemePalette::default_dark();
        let src = r#"pub fn hello() { let x = 42; // hello comment }"#;
        let base = syntax_highlights(src, &palette);
        assert!(!base.is_empty());
        let matches = find_query_match_ranges(src, "hello");
        assert_eq!(matches.len(), 2);
        let merged = overlay_highlights(base, &matches, HighlightStyle::default());
        let mut prev_end = 0;
        for (r, _) in &merged {
            assert!(r.start < r.end);
            assert!(r.start >= prev_end, "overlapping range: {r:?} after {prev_end}");
            assert!(src.is_char_boundary(r.start));
            assert!(src.is_char_boundary(r.end));
            prev_end = r.end;
        }
    }

    #[::core::prelude::v1::test]
    fn light_theme_syntax_uses_high_contrast_colors() {
        let dark = ThemePalette::default_dark();
        let light = ThemePalette::from_preset("light").unwrap();
        let src = r#"pub fn demo() { let s = "hi"; let n = 42; }"#;
        let dark_spans = syntax_highlights(src, &dark);
        let light_spans = syntax_highlights(src, &light);
        assert_eq!(dark_spans.len(), light_spans.len());
        assert_ne!(dark_spans[0].1.color, light_spans[0].1.color);
    }
}
