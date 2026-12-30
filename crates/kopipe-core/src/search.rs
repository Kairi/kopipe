mod chinese;
mod hangul;
mod japanese;
#[cfg(test)]
mod tests;

use crate::model::{ContentKind, HistoryItem};
use chinese::is_han;
pub use chinese::{is_first_guess, join_pinyin};
use ib_matcher::matcher::{IbMatcher, RomajiMatchConfig};
use japanese::*;
use ib_matcher::romaji::HepburnRomanizer;
use ib_matcher::unicode::case::{CharCaseExt, StrCaseExt};
use std::borrow::Cow;
use std::sync::LazyLock;

static HEPBURN_ROMANIZER: LazyLock<HepburnRomanizer> = LazyLock::new(HepburnRomanizer::default);

static KANA_ROMANIZER: LazyLock<HepburnRomanizer> =
    LazyLock::new(|| HepburnRomanizer::builder().kana(true).build());

static ROMAJI_CONFIG: LazyLock<RomajiMatchConfig<'static>> = LazyLock::new(|| {
    RomajiMatchConfig::builder()
        .romanizer(&HEPBURN_ROMANIZER)
        .case_insensitive(true)
        .partial_word(true)
        .allow_partial_pattern(true)
        .build()
});

static YOMIGANA_ROMAJI_CONFIG: LazyLock<RomajiMatchConfig<'static>> = LazyLock::new(|| {
    RomajiMatchConfig::builder()
        .romanizer(&HEPBURN_ROMANIZER)
        .case_insensitive(true)
        .partial_word(true)
        .allow_partial_pattern(false)
        .build()
});

/// Pre-warm the embedded Japanese romaji & Chinese pinyin dictionaries (e.g. on background thread at startup).
pub fn warm_romaji_dictionary() {
    let _ = &*HEPBURN_ROMANIZER;
    let _ = &*KANA_ROMANIZER;
    let _ = &*ROMAJI_CONFIG;
    let _ = &*YOMIGANA_ROMAJI_CONFIG;
    let _ = &*chinese::PINYIN;
}

/// Longer text is pasted, not typed. To look for its readings takes seconds and can overflow the stack.
const LONGEST_TYPED: usize = 256;

pub(crate) struct TermQuery<'a> {
    /// Lowercase, with katakana as hiragana.
    raw_lower: String,
    /// The same in Latin letters, if someone has typed only those so far. Compared with kana one by one.
    latin: Option<String>,
    kana: bool,
    /// Traditional and simplified Chinese are the same. One character is too short for that:
    /// 机 and 機 are different words in Japanese.
    simplify: bool,
    romaji: bool,
    matcher: Option<IbMatcher<'a>>,
    other_spellings: Vec<IbMatcher<'a>>,
    kana_readings: Vec<IbMatcher<'a>>,
    korean: Option<hangul::Typed>,
    zhuyin: Option<chinese::Zhuyin>,
    pinyin: Option<chinese::Pinyin>,
    reverse_romaji: Vec<String>,
}

impl<'a> TermQuery<'a> {
    pub(crate) fn new(term: &'a str, romaji: bool) -> Self {
        let short = term.len() <= LONGEST_TYPED;
        let romaji = romaji && short;
        let mut raw_lower = fold_search_text(term);
        let simplify = term.chars().filter(|ch| is_han(*ch)).count() > 1;
        if simplify {
            raw_lower = raw_lower.chars().map(chinese::simplified).collect();
        }
        let mut query = Self {
            kana: contains_kana(term),
            latin: None,
            raw_lower,
            simplify,
            romaji,
            matcher: None,
            other_spellings: Vec::new(),
            kana_readings: Vec::new(),
            korean: hangul::Typed::new(term).filter(|typed| romaji || short && typed.in_hangul),
            zhuyin: None,
            pinyin: None,
            reverse_romaji: Vec::new(),
        };
        if !romaji {
            return query;
        }
        // Pure digits/symbols (e.g. "499", "2026-12-28") have no CJK readings or IME spellings.
        let has_letter_or_non_ascii = term
            .chars()
            .any(|ch| !ch.is_ascii() || ch.is_ascii_alphabetic());
        if !has_letter_or_non_ascii {
            return query;
        }
        query.zhuyin = chinese::Zhuyin::new(term);
        // The direct search is enough for Japanese, Chinese and Korean letters, and it is much faster.
        query.matcher = term.contains(|ch| ch < '\u{2E80}').then(|| Self::build_matcher(term));
        query.pinyin = chinese::Pinyin::new(term);
        query.reverse_romaji = reverse_cjk_to_latin_candidates(term);
        let mut spellings: Vec<String> = normalize_japanese_romaji_alt(term).into_iter().collect();
        let unfinished = unfinished_romaji(term);
        // 金曜 is kinnyou in the dictionary, but signs and passports write kinyou.
        let split = spellings.first().map_or(term, String::as_str).to_ascii_lowercase();
        if split.contains("ny") {
            spellings.push(split.replace("nny", "ny").replace("ny", "nny"));
        }
        // Japanese input methods show １２がつ before 12月.
        let letters: String = term.chars().map(half_width).collect();
        let letters = (letters != term && unfinished.is_empty()).then_some(letters);
        query.kana_readings = std::iter::once(term)
            .chain(letters.as_deref())
            .filter_map(kana_reading_pattern)
            .map(|(pattern, all_kana)| Self::build_yomigana_matcher(&pattern, all_kana))
            .collect();
        spellings.extend(letters);
        spellings.extend(unfinished);
        query.latin = std::iter::once(&query.raw_lower)
            .chain(&spellings)
            .find(|spelling| spelling.is_ascii())
            .map(|spelling| spelling.to_ascii_lowercase());
        query.other_spellings = spellings.iter().map(|spelling| Self::build_matcher(spelling)).collect();
        query
    }

    fn pre_fold_pattern(pattern: &str) -> Cow<'_, str> {
        // ib-matcher 0.4.5 indexes its folded pattern using the original byte
        // offsets. Pre-fold only if a later character would have a different offset.
        if !pattern.is_ascii()
            && pattern
                .chars()
                .rev()
                .skip(1)
                .any(|ch| ch.to_simple_or_ascii_fold_case().len_utf8() != ch.len_utf8())
        {
            Cow::Owned(pattern.to_simple_or_ascii_fold_case())
        } else {
            Cow::Borrowed(pattern)
        }
    }

    fn build_matcher(pattern: &str) -> IbMatcher<'a> {
        let pattern = Self::pre_fold_pattern(pattern);
        IbMatcher::builder(pattern.as_ref())
            .romaji(ROMAJI_CONFIG.shallow_clone())
            .is_pattern_partial(true)
            .build()
    }

    fn build_yomigana_matcher(pattern: &str, all_kana: bool) -> IbMatcher<'a> {
        let pattern = Self::pre_fold_pattern(pattern);
        let builder = IbMatcher::builder(pattern.as_ref())
            .romaji(YOMIGANA_ROMAJI_CONFIG.shallow_clone())
            .is_pattern_partial(false);
        if all_kana {
            builder.plain(None).build()
        } else {
            builder.build()
        }
    }

    pub(crate) fn is_match(&self, haystack: &str) -> bool {
        if haystack.is_ascii() {
            if self.raw_lower.is_ascii() {
                return find_ascii_ci_slice(haystack.as_bytes(), self.raw_lower.as_bytes()).is_some()
                    || find_ascii_ci_any(haystack, &self.reverse_romaji).is_some();
            }
            if self.matcher.is_none() {
                return find_ascii_ci_any(haystack, &self.reverse_romaji).is_some();
            }
        }
        self.find_range_inner(haystack, false).or_else(|| self.pinyin.as_ref()?.find(haystack, haystack.len())).is_some()
    }

    fn find_start(&self, haystack: &str) -> Option<usize> {
        self.find_range(haystack).map(|r| r.start)
    }

    fn find_range(&self, haystack: &str) -> Option<std::ops::Range<usize>> {
        if haystack.is_ascii() {
            if self.raw_lower.is_ascii() {
                return find_ascii_ci_slice(haystack.as_bytes(), self.raw_lower.as_bytes())
                    .or_else(|| find_ascii_ci_any(haystack, &self.reverse_romaji));
            }
            if self.matcher.is_none() {
                return find_ascii_ci_any(haystack, &self.reverse_romaji);
            }
        }
        let found = self.find_range_inner(haystack, true);
        let end = found.as_ref().map_or(haystack.len(), |range| range.start);
        self.pinyin.as_ref().and_then(|pinyin| pinyin.find(haystack, end)).or(found)
    }

    fn find_range_inner(&self, haystack: &str, prefer_earliest: bool) -> Option<std::ops::Range<usize>> {
        self.find_as_typed(haystack, prefer_earliest)
            .or_else(|| self.other_spellings.iter().find_map(|spelling| find_spelling(spelling, haystack)))
            .or_else(|| self.find_in_other_letters(haystack))
            .or_else(|| self.find_reversed(haystack))
    }

    fn find_as_typed(&self, haystack: &str, prefer_earliest: bool) -> Option<std::ops::Range<usize>> {
        if self.raw_lower.is_empty() {
            return Some(0..0);
        }
        if let Some(range) = self.find_korean(haystack, true) {
            return Some(range);
        }
        let direct = || find_case_insensitive_range(haystack, std::slice::from_ref(&self.raw_lower), self.simplify);
        if !self.romaji {
            return direct();
        }
        if self.kana || !self.kana_readings.is_empty() || self.simplify || self.matcher.is_none() {
            let direct = direct();
            if direct
                .as_ref()
                .is_some_and(|r| !prefer_earliest || r.start == 0)
            {
                return direct;
            }
            let reading = (!haystack.is_ascii())
                .then(|| self.kana_readings.iter().filter_map(|reading| reading.find(haystack)).min_by_key(|m| m.start()))
                .flatten()
                .map(|m| m.start()..m.end());
            if let Some(best) = earlier_range(direct, reading) {
                return Some(best);
            }
        }
        self.matcher.as_ref()?.find(haystack).map(|m| m.start()..m.end())
    }

    fn find_korean(&self, haystack: &str, in_hangul: bool) -> Option<std::ops::Range<usize>> {
        self.korean.as_ref().filter(|typed| typed.in_hangul == in_hangul)?.find(haystack)
    }

    fn find_in_other_letters(&self, haystack: &str) -> Option<std::ops::Range<usize>> {
        if haystack.is_ascii() {
            return None;
        }
        if let Some(latin) = &self.latin
            && contains_kana(haystack)
            && let Some(range) = find_kana_romaji_match(haystack, latin)
        {
            return Some(range);
        }
        self.find_korean(haystack, false).or_else(|| self.zhuyin.as_ref()?.find(haystack))
    }

    /// Text that someone typed with the input method on by mistake, such as へっぉ for hello.
    fn find_reversed(&self, haystack: &str) -> Option<std::ops::Range<usize>> {
        find_case_insensitive_range(haystack, &self.reverse_romaji, false)
    }

    fn find_all_ranges(&self, haystack: &str) -> Vec<std::ops::Range<usize>> {
        if self.raw_lower.is_empty() || haystack.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        // Each comparison marks its own matches. One without any would look through the rest again after each mark.
        Self::add_all_ranges(haystack, &mut out, |text| self.find_as_typed(text, true));
        for spelling in &self.other_spellings {
            Self::add_all_ranges(haystack, &mut out, |text| find_spelling(spelling, text));
        }
        Self::add_all_ranges(haystack, &mut out, |text| self.find_in_other_letters(text));
        if let Some(pinyin) = &self.pinyin {
            Self::add_all_ranges(haystack, &mut out, |text| pinyin.find(text, text.len()));
        }
        // Otherwise の would also mark the start of every `node`.
        if out.is_empty() {
            Self::add_all_ranges(haystack, &mut out, |text| self.find_reversed(text));
        }
        out
    }

    fn add_all_ranges(
        haystack: &str,
        out: &mut Vec<std::ops::Range<usize>>,
        find: impl Fn(&str) -> Option<std::ops::Range<usize>>,
    ) {
        let mut offset = 0usize;
        while offset < haystack.len() {
            let slice = &haystack[offset..];
            let Some(rel) = find(slice) else {
                break;
            };
            let start = offset + rel.start;
            let end = offset + rel.end;
            if start < end && haystack.is_char_boundary(start) && haystack.is_char_boundary(end) {
                out.push(start..end);
                offset = end;
            } else {
                // Avoid infinite loops on zero-length matches.
                let step = slice.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                offset += step;
            }
        }
    }
}

/// Zero-allocation ASCII case-insensitive substring search (needle must be ASCII lowercase).
fn find_ascii_ci_slice(haystack: &[u8], needle_lower: &[u8]) -> Option<std::ops::Range<usize>> {
    let n = needle_lower.len();
    if n == 0 {
        return Some(0..0);
    }
    if n > haystack.len() {
        return None;
    }
    let first_lo = needle_lower[0];
    let first_hi = first_lo.to_ascii_uppercase();
    let limit = haystack.len() - n;
    if first_lo == first_hi {
        let mut i = 0;
        while i <= limit {
            if haystack[i] == first_lo
                && haystack[i + 1..i + n].eq_ignore_ascii_case(&needle_lower[1..])
            {
                return Some(i..i + n);
            }
            i += 1;
        }
    } else {
        let mut i = 0;
        while i <= limit {
            let b = haystack[i];
            if (b == first_lo || b == first_hi)
                && haystack[i + 1..i + n].eq_ignore_ascii_case(&needle_lower[1..])
            {
                return Some(i..i + n);
            }
            i += 1;
        }
    }
    None
}

fn find_ascii_ci_any(text: &str, needles: &[String]) -> Option<std::ops::Range<usize>> {
    if needles.is_empty() || text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    needles.iter().find_map(|needle| {
        if !needle.is_ascii() {
            return None;
        }
        find_ascii_ci_slice(bytes, needle.as_bytes())
    })
}

/// ASCII text has no readings, so only the term itself is compared with it.
fn find_spelling(spelling: &IbMatcher<'_>, haystack: &str) -> Option<std::ops::Range<usize>> {
    (!haystack.is_ascii()).then(|| spelling.find(haystack))?.map(|m| m.start()..m.end())
}

/// Try spellings in candidate order, sharing the lowercase text across all of them.
fn find_case_insensitive_range(
    text: &str,
    needles: &[String],
    simplify: bool,
) -> Option<std::ops::Range<usize>> {
    if needles.is_empty() || text.is_empty() {
        return None;
    }
    if text.is_ascii() {
        return find_ascii_ci_any(text, needles);
    }
    let mut remap = false;
    // Keep per-character lowercase (unlike str::to_lowercase for final Greek sigma).
    let mut lower = String::with_capacity(text.len());
    for (start, ch) in text.char_indices() {
        if ch.is_ascii() {
            lower.push(ch.to_ascii_lowercase());
        } else if simplify && is_han(ch) {
            lower.push(chinese::simplified(ch));
        } else {
            lower.extend(normalize_kana_char(ch).to_lowercase());
            remap |= lower.len() != start + ch.len_utf8();
        }
    }
    needles.iter().find_map(|needle| {
        let start = lower.find(needle)?;
        let end = start + needle.len();
        if !remap {
            return Some(start..end);
        }

        // Only replay a successful hit when lowercase changed byte widths.
        // Both offsets inside an expansion such as İ -> i + ◌̇ map to its start.
        let mut offset = 0;
        let mut original_start = 0;
        for (original, ch) in text.char_indices() {
            for lc in ch.to_lowercase() {
                if offset == start {
                    original_start = original;
                }
                if offset == end {
                    return (original_start < original).then_some(original_start..original);
                }
                offset += lc.len_utf8();
            }
        }
        Some(original_start..text.len())
    })
}

fn earlier_range(
    a: Option<std::ops::Range<usize>>,
    b: Option<std::ops::Range<usize>>,
) -> Option<std::ops::Range<usize>> {
    match (a, b) {
        (Some(a), Some(b)) => {
            if (a.start, a.end) <= (b.start, b.end) {
                Some(a)
            } else {
                Some(b)
            }
        }
        (a, b) => a.or(b),
    }
}

#[derive(Debug, Clone, Copy)]
enum NumericFilter {
    Gt(usize),
    Ge(usize),
    Lt(usize),
    Le(usize),
}

impl NumericFilter {
    fn parse_with_prefix(token: &str, prefix: &str) -> Option<Self> {
        let rest = token.strip_prefix(prefix)?;
        if let Some(n) = rest.strip_prefix(">=") {
            Some(Self::Ge(n.parse().ok()?))
        } else if let Some(n) = rest.strip_prefix("<=") {
            Some(Self::Le(n.parse().ok()?))
        } else if let Some(n) = rest.strip_prefix('>') {
            Some(Self::Gt(n.parse().ok()?))
        } else if let Some(n) = rest.strip_prefix('<') {
            Some(Self::Lt(n.parse().ok()?))
        } else {
            None
        }
    }

    fn matches(self, val: usize) -> bool {
        match self {
            Self::Gt(n) => val > n,
            Self::Ge(n) => val >= n,
            Self::Lt(n) => val < n,
            Self::Le(n) => val <= n,
        }
    }
}

/// Convert a `YYYY-MM-DD` date string to epoch milliseconds using a fixed UTC offset (used in tests).
#[cfg(test)]
fn parse_ymd_ms(s: &str, end_of_day: bool, utc_offset_ms: i64) -> Option<i64> {
    let (y, m, d) = parse_ymd_parts(s)?;
    let base_ms = crate::snippet::days_from_civil(y, m.into(), d.into()) * 86_400_000 - utc_offset_ms;
    if end_of_day {
        Some(base_ms.saturating_add(86_400_000 - 1))
    } else {
        Some(base_ms)
    }
}

fn parse_ymd_parts(s: &str) -> Option<(i64, u32, u32)> {
    let mut parts = s.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

fn parse_ymd_local_ms(s: &str, end_of_day: bool) -> Option<i64> {
    let (y, m, d) = parse_ymd_parts(s)?;
    let (start_ms, end_ms) = crate::snippet::local_day_bounds_ms(y, m, d)?;
    Some(if end_of_day { end_ms } else { start_ms })
}

/// `today` and `yesterday` are calendar days, like a written date. `24h` is elapsed time.
fn named_day_ms(name: &str, now_ms: i64, end_of_day: bool) -> Option<i64> {
    let today = crate::snippet::local_day_start_ms(now_ms)?;
    match (name, end_of_day) {
        ("today", false) => Some(today),
        ("today", true) => Some(now_ms),
        ("yesterday", false) => crate::snippet::local_day_start_ms(today - 1),
        ("yesterday", true) => Some(today - 1),
        _ => None,
    }
}

fn parse_time_filter_ms(rest: &str, end_of_day: bool) -> Option<i64> {
    let low = rest.trim().to_ascii_lowercase();
    if low.is_empty() {
        return None;
    }
    if let Some(abs_ms) = parse_ymd_local_ms(&low, end_of_day) {
        return Some(abs_ms);
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    if let Some(day_ms) = named_day_ms(&low, now_ms, end_of_day) {
        return Some(day_ms);
    }
    let delta_ms: i64 = match low.as_str() {
        "week" => 7 * 24 * 3_600 * 1_000,
        "month" => 30 * 24 * 3_600 * 1_000,
        _ => {
            let (num_str, mult_ms) = if let Some(s) = low.strip_suffix('m') {
                (s, 60 * 1_000i64)
            } else if let Some(s) = low.strip_suffix('h') {
                (s, 3_600 * 1_000i64)
            } else if let Some(s) = low.strip_suffix('d') {
                (s, 24 * 3_600 * 1_000i64)
            } else {
                (low.strip_suffix('w')?, 7 * 24 * 3_600 * 1_000i64)
            };
            let n: i64 = num_str.parse().ok()?;
            n.saturating_mul(mult_ms)
        }
    };
    Some(now_ms.saturating_sub(delta_ms))
}

fn parse_after_filter_ms(token: &str) -> Option<i64> {
    let rest = token.strip_prefix("after:")?;
    parse_time_filter_ms(rest, false)
}

fn parse_before_filter_ms(token: &str) -> Option<i64> {
    let rest = token.strip_prefix("before:")?;
    parse_time_filter_ms(rest, true)
}

/// Fields read by the matcher. A database scan can borrow these directly
/// from the current row without copying the clip or parsing its MIME list.
#[derive(Clone, Copy)]
pub struct HistoryFields<'a> {
    pub text_content: Option<&'a str>,
    pub link_title: Option<&'a str>,
    pub link_description: Option<&'a str>,
    pub source_app: Option<&'a str>,
    pub source_title: Option<&'a str>,
    pub hostname: &'a str,
    pub kind: ContentKind,
    pub use_count: u64,
    pub last_used_at_ms: i64,
    pub pinned: bool,
}

impl<'a> From<&'a HistoryItem> for HistoryFields<'a> {
    fn from(item: &'a HistoryItem) -> Self {
        Self {
            text_content: item.text_content.as_deref(),
            link_title: item.link.as_ref().and_then(|link| link.title.as_deref()),
            link_description: item.link.as_ref().and_then(|link| link.description.as_deref()),
            source_app: item.source_app.as_deref(),
            source_title: item.source_title.as_deref(),
            hostname: &item.hostname,
            kind: item.kind,
            use_count: item.use_count,
            last_used_at_ms: item.last_used_at_ms,
            pinned: item.pinned,
        }
    }
}

/// Multi-term incremental search matcher that finds Japanese, Chinese and Korean text from what someone
/// has typed so far, with or without an input method (romaji, kana, pinyin, Zhuyin, romaja, Hangul),
/// and structured filters (`len:>100`, `uses:>2`, `app:firefox`, `host:omarchy`, `after:24h`, `before:2026-12-20`, `kind:url`, `dir:kopipe`).
pub struct KopipeMatcher<'a> {
    pub(crate) query: &'a str,
    terms: Vec<TermQuery<'a>>,
    length_filters: Vec<NumericFilter>,
    uses_filters: Vec<NumericFilter>,
    app_filters: Vec<String>,
    host_filters: Vec<String>,
    kind_filters: Vec<crate::model::ContentKind>,
    after_ms_filters: Vec<i64>,
    before_ms_filters: Vec<i64>,
    dir_filters: Vec<String>,
}

impl<'a> KopipeMatcher<'a> {
    pub fn new(query: &'a str) -> Self {
        Self::with_romaji(query, true)
    }

    pub fn with_romaji(query: &'a str, romaji_search: bool) -> Self {
        let mut terms = Vec::new();
        let mut length_filters = Vec::new();
        let mut uses_filters = Vec::new();
        let mut app_filters = Vec::new();
        let mut host_filters = Vec::new();
        let mut kind_filters = Vec::new();
        let mut after_ms_filters = Vec::new();
        let mut before_ms_filters = Vec::new();
        let mut dir_filters = Vec::new();
        for tok in query.split_whitespace().filter(|t| !t.is_empty()) {
            if let Some(lf) = NumericFilter::parse_with_prefix(tok, "len:") {
                length_filters.push(lf);
            } else if let Some(uf) = NumericFilter::parse_with_prefix(tok, "uses:") {
                uses_filters.push(uf);
            } else if let Some(app) = tok.strip_prefix("app:").filter(|s| !s.is_empty()) {
                app_filters.push(app.to_ascii_lowercase());
            } else if let Some(host) = tok.strip_prefix("host:").filter(|s| !s.is_empty()) {
                host_filters.push(host.to_ascii_lowercase());
            } else if let Some(dir) = tok
                .strip_prefix("dir:")
                .or_else(|| tok.strip_prefix("cwd:"))
                .filter(|s| !s.is_empty())
            {
                dir_filters.push(dir.to_ascii_lowercase());
            } else if let Some(kind_raw) = tok.strip_prefix("kind:").filter(|s| !s.is_empty()) {
                let low = kind_raw.to_ascii_lowercase();
                if matches!(low.as_str(), "text" | "url" | "code" | "image" | "file" | "color") {
                    kind_filters.push(crate::model::ContentKind::parse(&low));
                } else {
                    terms.push(TermQuery::new(tok, romaji_search));
                }
            } else if let Some(after_ms) = parse_after_filter_ms(tok) {
                after_ms_filters.push(after_ms);
            } else if let Some(before_ms) = parse_before_filter_ms(tok) {
                before_ms_filters.push(before_ms);
            } else {
                terms.push(TermQuery::new(tok, romaji_search));
            }
        }
        // The space bar is the first tone in Zhuyin, so the keys of one word can look like several terms.
        if romaji_search && let Some(zhuyin) = chinese::Zhuyin::from_keys(query) {
            for term in &mut terms {
                term.zhuyin = Some(zhuyin.clone());
            }
        }
        Self {
            query,
            terms,
            length_filters,
            uses_filters,
            app_filters,
            host_filters,
            kind_filters,
            after_ms_filters,
            before_ms_filters,
            dir_filters,
        }
    }

    pub fn matches_secret(&self, secret: &crate::SecretSummary) -> bool {
        let fields = [
            secret.label.as_str(),
            secret.detector.as_str(),
            secret.source_app.as_deref().unwrap_or(secret.detector.as_str()),
        ];
        self.terms
            .iter()
            .all(|term| fields.iter().any(|field| term.is_match(field)))
    }

    pub fn sql_kind_filters(&self) -> &[crate::model::ContentKind] {
        &self.kind_filters
    }

    pub fn sql_after_ms(&self) -> Option<i64> {
        self.after_ms_filters.iter().copied().max()
    }

    pub fn sql_before_ms(&self) -> Option<i64> {
        self.before_ms_filters.iter().copied().min()
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
            && self.length_filters.is_empty()
            && self.uses_filters.is_empty()
            && self.app_filters.is_empty()
            && self.host_filters.is_empty()
            && self.kind_filters.is_empty()
            && self.after_ms_filters.is_empty()
            && self.before_ms_filters.is_empty()
            && self.dir_filters.is_empty()
    }

    pub fn matches_timestamp(&self, ts_ms: Option<i64>) -> bool {
        if !self.after_ms_filters.is_empty() {
            let Some(ts) = ts_ms else {
                return false;
            };
            if !self.after_ms_filters.iter().all(|&cutoff| ts >= cutoff) {
                return false;
            }
        }
        if !self.before_ms_filters.is_empty() {
            let Some(ts) = ts_ms else {
                return false;
            };
            if !self.before_ms_filters.iter().all(|&cutoff| ts <= cutoff) {
                return false;
            }
        }
        true
    }

    pub fn matches_dir(&self, cwd: Option<&str>) -> bool {
        if self.dir_filters.is_empty() {
            return true;
        }
        let Some(dir) = cwd else {
            return false;
        };
        // A filter ends at the first space, so it names "my project" as "myproject".
        let plain = |dir: &str| dir.to_ascii_lowercase().replace(char::is_whitespace, "");
        let dir_lower = plain(dir);
        let home_lower = crate::user_home_dir().map(|p| plain(&p.to_string_lossy()));
        self.dir_filters.iter().all(|f| {
            if dir_lower.contains(f) {
                return true;
            }
            if let Some(home) = home_lower.as_deref() {
                if let Some(rest) = f.strip_prefix("~/").or_else(|| f.strip_prefix("~\\")) {
                    let expanded_unix = format!("{home}/{rest}");
                    let expanded_win = format!("{home}\\{rest}");
                    return dir_lower.contains(&expanded_unix)
                        || dir_lower.contains(&expanded_win);
                }
                if f == "~" {
                    return dir_lower == home;
                }
            }
            false
        })
    }

    pub fn matches_shell_entry(
        &self,
        command: &str,
        shell: &str,
        cwd: Option<&str>,
        timestamp_ms: Option<i64>,
    ) -> bool {
        if !self.length_filters.is_empty() {
            let char_len = command.chars().count();
            if !self.length_filters.iter().all(|f| f.matches(char_len)) {
                return false;
            }
        }
        if !self.matches_timestamp(timestamp_ms) {
            return false;
        }
        if !self.matches_dir(cwd) {
            return false;
        }
        if !self.app_filters.is_empty() {
            let shell_lower = shell.to_ascii_lowercase();
            if !self.app_filters.iter().all(|a| shell_lower.contains(a)) {
                return false;
            }
        }
        if self.terms.is_empty() {
            return true;
        }
        self.terms.iter().all(|m| {
            m.is_match(command)
                || m.is_match(shell)
                || cwd.is_some_and(|d| m.is_match(d))
        })
    }

    pub fn matches_text(&self, haystack: &str) -> bool {
        if !self.length_filters.is_empty() {
            let char_len = haystack.chars().count();
            if !self.length_filters.iter().all(|f| f.matches(char_len)) {
                return false;
            }
        }
        if self.terms.is_empty() {
            return true;
        }
        self.terms.iter().all(|m| m.is_match(haystack))
    }

    /// Locate the earliest text hit without collecting every occurrence in a log.
    /// Structured filters select entries and have no text span.
    pub fn first_match_range(&self, haystack: &str) -> Option<std::ops::Range<usize>> {
        self.terms
            .iter()
            .filter_map(|term| term.find_range(haystack))
            .filter(|range| !range.is_empty() && haystack.get(range.clone()).is_some())
            .min_by_key(|range| (range.start, range.end))
    }

    /// Return sorted, non-overlapping UTF-8 byte ranges in `haystack` matched by any query term
    /// (direct text, other spellings and scripts, and text typed with an input method by mistake).
    pub fn find_match_ranges(&self, haystack: &str) -> Vec<std::ops::Range<usize>> {
        if self.terms.is_empty() || haystack.is_empty() {
            return Vec::new();
        }
        let mut raw: Vec<std::ops::Range<usize>> = Vec::new();
        for term in &self.terms {
            raw.extend(term.find_all_ranges(haystack));
        }
        if raw.is_empty() {
            return raw;
        }
        raw.sort_by_key(|r| (r.start, r.end));
        let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(raw.len());
        for r in raw {
            if let Some(last) = merged.last_mut()
                && r.start <= last.end
            {
                if r.end > last.end {
                    last.end = r.end;
                }
            } else {
                merged.push(r);
            }
        }
        merged
    }

    pub fn matches_item(&self, item: &HistoryItem) -> bool {
        self.matches_fields(item.into())
    }

    pub fn matches_fields(&self, item: HistoryFields<'_>) -> bool {
        if !self.length_filters.is_empty() {
            let char_len = item.text_content
                .map(|t| t.chars().count())
                .unwrap_or(0);
            if !self.length_filters.iter().all(|f| f.matches(char_len)) {
                return false;
            }
        }
        if !self.uses_filters.is_empty() {
            let uses = item.use_count as usize;
            if !self.uses_filters.iter().all(|f| f.matches(uses)) {
                return false;
            }
        }
        if !self.app_filters.is_empty() {
            let app_lower = item.source_app
                .unwrap_or("")
                .to_ascii_lowercase();
            if !self.app_filters.iter().all(|a| app_lower.contains(a)) {
                return false;
            }
        }
        if !self.host_filters.is_empty() {
            let host_lower = item.hostname.to_ascii_lowercase();
            if !self.host_filters.iter().all(|h| host_lower.contains(h)) {
                return false;
            }
        }
        if !self.kind_filters.is_empty() && !self.kind_filters.contains(&item.kind) {
            return false;
        }
        if !self.matches_timestamp(Some(item.last_used_at_ms)) {
            return false;
        }
        if !self.dir_filters.is_empty() {
            let haystack_dir = item.source_title.unwrap_or("");
            if !self.matches_dir(Some(haystack_dir))
                && !item.text_content
                    .is_some_and(|t| self.matches_dir(Some(t)))
            {
                return false;
            }
        }
        if self.terms.is_empty() {
            return true;
        }
        let texts = [
            item.text_content,
            item.link_title,
            item.link_description,
            item.source_app,
            item.source_title,
        ];
        self.terms.iter().all(|matcher| {
            texts.iter().flatten().any(|text| matcher.is_match(text))
                || matcher.is_match(item.hostname)
                || matcher.is_match(item.kind.label())
        })
    }

    /// Higher score sorts earlier. Combines pinned boost, text-start match boost,
    /// frecency (`use_count`), and recency (`last_used_at_ms`).
    pub fn score_item(&self, item: &HistoryItem) -> i64 {
        self.score_fields(item.into())
    }

    pub fn score_fields(&self, item: HistoryFields<'_>) -> i64 {
        let mut score: i64 = item.last_used_at_ms / 1_000;
        score += (item.use_count.min(100) as i64) * 300;
        if item.pinned {
            score += 3_600 * 24;
        }
        if let Some(first) = self.terms.first()
            && let Some(pos) = [item.text_content, item.link_title]
                .into_iter()
                .flatten()
                .filter_map(|text| first.find_start(text))
                .min()
        {
            if pos == 0 {
                score += 7_200;
            } else {
                score += 1_800;
            }
        }
        score
    }
}

