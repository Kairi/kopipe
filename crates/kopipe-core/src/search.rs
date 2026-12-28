mod chinese;
mod hangul;

use crate::model::{ContentKind, HistoryItem};
use chinese::is_han;
pub use chinese::{is_first_guess, join_pinyin};
use ib_matcher::matcher::{IbMatcher, RomajiMatchConfig};
use ib_matcher::pinyin::PinyinNotation;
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

fn contains_kana(s: &str) -> bool {
    s.chars().any(|c| {
        let u = c as u32;
        (0x3041..=0x3096).contains(&u) || (0x30A1..=0x30F6).contains(&u) || c == 'ー'
    })
}

fn contains_kana_letter(s: &str) -> bool {
    s.chars().any(|c| {
        let u = c as u32;
        (0x3041..=0x3096).contains(&u)
            || (0x30A1..=0x30F6).contains(&u)
            || (0xFF66..=0xFF9D).contains(&u)
    })
}

/// Converts Japanese kana spans in `term` into `ib-romaji`'s canonical Hepburn
/// representation (including `n'` before vowels/y and geminate consonants for `っ`)
/// so a yomigana query like `"ほぞん"` or `"写真をほぞん"` matches Kanji (`"保存"`,
/// `"写真を保存"`). Returns `(pattern, all_kana)` where `all_kana` is true when every
/// character in `term` was converted from kana.
fn kana_reading_pattern(term: &str) -> Option<(String, bool)> {
    if !contains_kana_letter(term) {
        return None;
    }

    let kana = &*KANA_ROMANIZER;
    let mut out = String::with_capacity(term.len() * 2);
    let mut i = 0usize;
    let mut converted_any = false;
    let mut all_kana = true;

    while i < term.len() {
        let rest = &term[i..];
        if let Some((len, romaji)) = kana.romanize_kana(rest) {
            let chunk = &rest[..len];
            // Standalone sokuon (っ/ッ/ｯ) without a following consonant kana is mapped to
            // "tsu" by ib-romaji, which would falsely match つ readings (e.g. せっ -> 説明).
            if matches!(chunk, "っ" | "ッ" | "ｯ") {
                out.push_str(chunk);
                all_kana = false;
            } else {
                out.push_str(romaji);
                converted_any = true;
            }
            i += len;
        } else {
            let ch = rest.chars().next()?;
            out.push(ch);
            all_kana = false;
            i += ch.len_utf8();
        }
    }

    converted_any.then_some((out, all_kana))
}

/// Input methods show けんさｋ before けんさく. Returns that in the letters typed so far, `kensak`.
/// Many people type ち as ti, but the dictionary has only chi. So a last ｔ is also read as c.
fn unfinished_romaji(term: &str) -> Vec<String> {
    let before = term.trim_end_matches(|ch| half_width(ch).is_ascii_alphabetic());
    let typed: String = term[before.len()..].chars().map(half_width).collect();
    let hepburn = match typed.as_str() {
        "" => return Vec::new(),
        "t" => "c",
        "ty" => "ch",
        "h" => "f",
        "sy" => "sh",
        "z" | "zy" | "jy" => "j",
        _ => "",
    };
    // Full-width letters come from an input method too.
    let full_width = !term.ends_with(&typed);
    let mut starts = vec![before.to_string(), before.chars().map(half_width).collect()];
    starts.dedup();
    let mut spellings = Vec::new();
    for start in starts {
        // After a converted character such as 様, all of `start` is confirmed text.
        let reading = kana_reading_pattern(&start).filter(|_| !start.ends_with(is_han)).map(|(romaji, _)| romaji);
        let Some(mut start) = reading.or(full_width.then_some(start)) else { break };
        if typed.starts_with('y') && before.ends_with(['ん', 'ン']) {
            start.push('\'');
        }
        for typed in [typed.as_str(), hepburn].into_iter().filter(|typed| !typed.is_empty()) {
            spellings.push(match start.strip_suffix(['っ', 'ッ']) {
                Some(start) => format!("{start}{}{typed}", &typed[..1]),
                None => format!("{start}{typed}"),
            });
        }
    }
    spellings
}

/// Full-width letters, digits and signs as the usual ones.
fn half_width(ch: char) -> char {
    match ch {
        '！'..='～' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
        _ => ch,
    }
}

/// Lowercase text in which すまほ and スマホ are the same word.
fn fold_search_text(text: &str) -> String {
    // One character at a time, as in `find_case_insensitive_range`. A whole word ends in another Greek sigma.
    text.chars().flat_map(char::to_lowercase).map(normalize_kana_char).collect()
}

/// Both scripts take three bytes per character, so this keeps byte offsets.
fn normalize_kana_char(c: char) -> char {
    let u = c as u32;
    if (0x30A1..=0x30F6).contains(&u) {
        char::from_u32(u - 0x60).unwrap_or(c)
    } else {
        c
    }
}

/// Directly matches an ASCII Romaji query (Hepburn, Kunrei-shiki, or Japanese IME input such as
/// `sosite` -> `そして`, `tyotto` -> `ちょっと`, `tukau` -> `使う`/`つかう`, `yokatta` -> `よかった`,
/// `ko-hi-` -> `コーヒー`, including trailing partial syllables like `sosit` -> `そして`) against
/// Hiragana and Katakana text, returning the matched UTF-8 byte range in `haystack`.
fn find_kana_romaji_match(haystack: &str, pat_lower: &str) -> Option<std::ops::Range<usize>> {
    if pat_lower.is_empty() {
        return None;
    }
    let tokens: Vec<(usize, usize, char)> = haystack
        .char_indices()
        .map(|(start, ch)| (start, start + ch.len_utf8(), normalize_kana_char(ch)))
        .collect();

    for start_idx in 0..tokens.len() {
        // Only start a kana-romaji match at a kana char or an ASCII char matching the first byte.
        let ch = tokens[start_idx].2;
        let is_kana = is_hiragana_or_prolonged(ch);
        if !is_kana && !ch.to_ascii_lowercase().eq(&char::from(pat_lower.as_bytes()[0])) {
            continue;
        }
        if let Some(end_idx) = match_kana_at(&tokens, start_idx, pat_lower, 0)
            && end_idx > start_idx
        {
            let matched_has_kana = tokens[start_idx..end_idx]
                .iter()
                .any(|&(_, _, c)| is_hiragana_or_prolonged(c));
            if matched_has_kana {
                return Some(tokens[start_idx].0..tokens[end_idx - 1].1);
            }
        }
    }
    None
}

fn is_hiragana_or_prolonged(c: char) -> bool {
    let u = c as u32;
    (0x3041..=0x3096).contains(&u) || c == 'ー'
}

fn match_kana_at(
    tokens: &[(usize, usize, char)],
    idx: usize,
    pat: &str,
    depth: usize,
) -> Option<usize> {
    if pat.is_empty() {
        return Some(idx);
    }
    if idx >= tokens.len() || depth > 96 {
        return None;
    }

    let c = tokens[idx].2;

    // 1. Sokuon 'っ': doubles the next consonant (e.g. yokatta -> よかった) or matches ltu/xtu/ltsu/xtsu.
    if c == 'っ' {
        if let Some(next_tok) = tokens.get(idx + 1) {
            let next_chars: Vec<char> = tokens[idx + 1..tokens.len().min(idx + 3)]
                .iter()
                .map(|t| t.2)
                .collect();
            if let Some(leads) = next_leading_consonants(&next_chars, 0) {
                for lead in leads {
                    if let Some(rest) = pat.strip_prefix(lead)
                        && !rest.is_empty()
                        && let Some(end) = match_kana_at(tokens, idx + 1, rest, depth + 1)
                    {
                        return Some(end);
                    }
                }
            }
            let _ = next_tok;
        }
        for opt in ["ltsu", "xtsu", "ltu", "xtu"] {
            if let Some(rest) = pat.strip_prefix(opt)
                && let Some(end) = match_kana_at(tokens, idx + 1, rest, depth + 1)
            {
                return Some(end);
            }
            if opt.starts_with(pat) {
                return Some(idx + 1);
            }
        }
        return None;
    }

    // 2. Syllabic nasal 'ん': matches "nn", "n'", "n", or "m" before b/p/m.
    if c == 'ん' {
        for opt in ["nn", "n'", "n", "m"] {
            if let Some(rest) = pat.strip_prefix(opt)
                && let Some(end) = match_kana_at(tokens, idx + 1, rest, depth + 1)
            {
                return Some(end);
            }
        }
        return None;
    }

    // 3. 2-char kana digraphs (e.g. しゃ -> sha/sya, ちゅ -> chu/tyu/cyu, ふぃ -> fi).
    if idx + 1 < tokens.len()
        && let Some(opts) = digraph_romaji(c, tokens[idx + 1].2)
    {
        for &opt in opts {
            if let Some(rest) = pat.strip_prefix(opt)
                && let Some(end) = match_kana_at(tokens, idx + 2, rest, depth + 1)
            {
                return Some(end);
            }
            if opt.starts_with(pat) {
                return Some(idx + 2);
            }
        }
    }

    // 4. Single kana (covers both Kunrei-shiki and Hepburn: si/shi, ti/chi, tu/tsu, hu/fu, zi/ji, etc.).
    if let Some(opts) = single_kana_romaji(c) {
        for &opt in opts {
            if let Some(rest) = pat.strip_prefix(opt)
                && let Some(end) = match_kana_at(tokens, idx + 1, rest, depth + 1)
            {
                return Some(end);
            }
            if opt.starts_with(pat) {
                return Some(idx + 1);
            }
        }
        return None;
    }

    // 5. Literal pass-through for mixed ASCII + Kana tokens (e.g. "rustの" matched by "rustno").
    if c.is_ascii() {
        let lc = c.to_ascii_lowercase() as u8;
        if pat.as_bytes()[0] == lc {
            return match_kana_at(tokens, idx + 1, &pat[1..], depth + 1);
        }
    }

    None
}

/// Normalizes Japanese IME-style `nn` and Kunrei-shiki syllables (`si`->`shi`, `ti`->`chi`,
/// `tu`->`tsu`, `hu`->`fu`, `zi`->`ji`, `sya`/`tya`/`zya`->`sha`/`cha`/`ja`, etc.) into
/// Hepburn form so `ib-romaji` also matches Kanji words typed in Kunrei-shiki (e.g. `zikan` -> 時間,
/// `tizu` -> 地図, `syasin` -> 写真, `tukau` -> 使う).
fn normalize_japanese_romaji_alt(term: &str) -> Option<String> {
    let nn_norm = normalize_japanese_ime_nn(term);
    let base = nn_norm.as_deref().unwrap_or(term);
    let mut out = String::with_capacity(base.len() + 4);
    let lower = base.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    let mut changed = nn_norm.is_some();

    while i < bytes.len() {
        let rem = &lower[i..];
        let replaced = if rem.starts_with("sya") {
            Some(("sha", 3))
        } else if rem.starts_with("syu") {
            Some(("shu", 3))
        } else if rem.starts_with("syo") {
            Some(("sho", 3))
        } else if rem.starts_with("sye") {
            Some(("she", 3))
        } else if rem.starts_with("tya") || rem.starts_with("cya") {
            Some(("cha", 3))
        } else if rem.starts_with("tyu") || rem.starts_with("cyu") {
            Some(("chu", 3))
        } else if rem.starts_with("tyo") || rem.starts_with("cyo") {
            Some(("cho", 3))
        } else if rem.starts_with("tye") || rem.starts_with("cye") {
            Some(("che", 3))
        } else if rem.starts_with("zya") || rem.starts_with("jya") {
            Some(("ja", 3))
        } else if rem.starts_with("zyu") || rem.starts_with("jyu") {
            Some(("ju", 3))
        } else if rem.starts_with("zyo") || rem.starts_with("jyo") {
            Some(("jo", 3))
        } else if rem.starts_with("zye") || rem.starts_with("jye") {
            Some(("je", 3))
        } else if rem.starts_with("si") {
            Some(("shi", 2))
        } else if rem.starts_with("ti") {
            Some(("chi", 2))
        } else if rem.starts_with("tu") {
            Some(("tsu", 2))
        } else if rem.starts_with("hu") {
            Some(("fu", 2))
        } else if rem.starts_with("zi") {
            Some(("ji", 2))
        } else {
            None
        };

        if let Some((rep, step)) = replaced {
            out.push_str(rep);
            i += step;
            changed = true;
        } else {
            let ch = base[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    changed.then_some(out)
}

/// Normalizes Japanese IME-style `nn` for `ん` before consonants or at word end
/// (e.g. `kennsaku` -> `kensaku`, `nihonngo` -> `nihongo`, `nihonn` -> `nihon`),
/// while keeping `nn` before vowels/y (`kinnyou`, `connect`) intact because
/// `ib-romaji`'s Hepburn IME mode already handles `nn` before vowels/y.
fn normalize_japanese_ime_nn(term: &str) -> Option<String> {
    let bytes = term.as_bytes();
    let mut out = String::with_capacity(term.len());
    let mut i = 0;
    let mut changed = false;

    while i < bytes.len() {
        if i + 1 < bytes.len()
            && bytes[i].eq_ignore_ascii_case(&b'n')
            && bytes[i + 1].eq_ignore_ascii_case(&b'n')
        {
            let next = bytes.get(i + 2).copied().map(|b| b.to_ascii_lowercase());
            let followed_by_vowel_or_y = matches!(
                next,
                Some(b'a' | b'i' | b'u' | b'e' | b'o' | b'y' | b'\'')
            );
            if !followed_by_vowel_or_y {
                out.push(bytes[i] as char);
                i += 2;
                changed = true;
                continue;
            }
        }
        // Safe for UTF-8: copy full char when non-ASCII
        let ch = term[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }

    changed.then_some(out)
}

/// Collects reverse CJK-to-Latin candidates for Japanese (Kana -> Romaji),
/// Korean (2-Beolsik Hangul -> QWERTY & Revised Romanization), and Chinese
/// (Hanzi -> Pinyin & Bopomofo/Zhuyin -> QWERTY).
fn reverse_cjk_to_latin_candidates(term: &str) -> Vec<String> {
    let mut out = kana_to_romaji_candidates(term);

    out.extend(hangul::latin(term));
    out.extend(chinese::zhuyin_to_keys(term));
    out.extend(hanzi_to_pinyin_candidates(term));

    // Nearly every text has the one letter of ㄱ (r) or あ (a) in it.
    out.retain(|s| s.len() > 1 || term.chars().all(|ch| half_width(ch).is_ascii()));
    out.sort();
    out.dedup();
    out
}

/// Converts Chinese Hanzi (or mixed Hanzi+ASCII) queries into Pinyin Latin candidates
/// using `ib-matcher`'s embedded Pinyin dictionary (e.g. `北京` -> `beijing`,
/// `和llo` -> `hello`, `git胡b` -> `github`, `润` -> `run`).
fn hanzi_to_pinyin_candidates(term: &str) -> Vec<String> {
    if !term.contains(is_han) {
        return Vec::new();
    }

    const MAX_CANDIDATES: usize = 24;
    let mut results: Vec<String> = vec![String::new()];

    for ch in term.chars() {
        if is_han(ch) {
            let mut opts: Vec<&str> = Vec::new();
            for py in chinese::PINYIN.get_pinyins(ch) {
                if let Some(s) = py.notation(PinyinNotation::Ascii)
                    && !opts.contains(&s)
                {
                    opts.push(s);
                }
            }
            if !opts.is_empty() {
                expand_candidates(&mut results, &opts, MAX_CANDIDATES);
                continue;
            }
        }
        let mut buf = [0u8; 4];
        let s = half_width(ch).to_ascii_lowercase().encode_utf8(&mut buf);
        for r in &mut results {
            r.push_str(s);
        }
    }

    results.retain(|s| !s.is_empty());
    results
}

/// Converts Japanese Kana (and fullwidth Latin) queries typed with IME accidentally ON
/// back into likely Latin keystroke candidates (e.g. `ふぃね` -> `fine`, `へっぉ` -> `hello`,
/// `かｒご` -> `cargo`, `ぎｔふｂ` -> `github`, `でｐぉｙ` -> `deploy`).
fn kana_to_romaji_candidates(term: &str) -> Vec<String> {
    let needs_reverse = term.chars().any(|c| {
        let u = c as u32;
        (0x3041..=0x3096).contains(&u) // Hiragana
            || (0x30A1..=0x30F6).contains(&u) // Katakana
            || (0xFF01..=0xFF5E).contains(&u) // Fullwidth ASCII
    });
    if !needs_reverse {
        return Vec::new();
    }

    // Normalize Katakana -> Hiragana and Fullwidth ASCII -> lowercase ASCII.
    let chars: Vec<char> = term
        .chars()
        .map(|c| {
            let u = c as u32;
            if (0x30A1..=0x30F6).contains(&u) {
                char::from_u32(u - 0x60).unwrap_or(c)
            } else {
                half_width(c).to_ascii_lowercase()
            }
        })
        .collect();

    const MAX_CANDIDATES: usize = 24;
    let mut results: Vec<String> = vec![String::new()];
    let mut i = 0usize;

    while i < chars.len() {
        // Sokuon 'っ' doubles the leading consonant of the following kana/ASCII letter
        // (e.g. へっぉ -> he + l + lo = hello, あっｐぇ -> a + p + p + le = apple).
        if chars[i] == 'っ' {
            if let Some(next_opts) = next_leading_consonants(&chars, i + 1) {
                expand_candidates(&mut results, &next_opts, MAX_CANDIDATES);
            } else {
                expand_candidates(&mut results, &["ltu", "xtu", "t"], MAX_CANDIDATES);
            }
            i += 1;
            continue;
        }

        // 2-char kana digraphs first (longest match).
        if i + 1 < chars.len()
            && let Some(opts) = digraph_romaji(chars[i], chars[i + 1])
        {
            expand_candidates(&mut results, opts, MAX_CANDIDATES);
            i += 2;
            continue;
        }

        // Single kana.
        if let Some(opts) = single_kana_romaji(chars[i]) {
            expand_candidates(&mut results, opts, MAX_CANDIDATES);
            i += 1;
            continue;
        }

        // Pass through ASCII / punctuation as-is.
        let mut buf = [0u8; 4];
        let s = chars[i].encode_utf8(&mut buf);
        for r in &mut results {
            r.push_str(s);
        }
        i += 1;
    }

    results.retain(|s| !s.is_empty());
    results.sort();
    results.dedup();
    results
}

fn expand_candidates(results: &mut Vec<String>, opts: &[&str], limit: usize) {
    if opts.is_empty() {
        return;
    }
    if opts.len() == 1 {
        let suffix = opts[0];
        for r in results.iter_mut() {
            r.push_str(suffix);
        }
        return;
    }
    let mut next = Vec::with_capacity((results.len() * opts.len()).min(limit));
    for base in results.iter() {
        for &opt in opts {
            if next.len() >= limit {
                break;
            }
            let mut s = String::with_capacity(base.len() + opt.len());
            s.push_str(base);
            s.push_str(opt);
            next.push(s);
        }
        if next.len() >= limit {
            break;
        }
    }
    *results = next;
}

fn next_leading_consonants(chars: &[char], idx: usize) -> Option<Vec<&'static str>> {
    let &c = chars.get(idx)?;
    if c.is_ascii_alphabetic() {
        let letter: &'static str = match c {
            'a' => "a", 'b' => "b", 'c' => "c", 'd' => "d", 'e' => "e", 'f' => "f", 'g' => "g",
            'h' => "h", 'i' => "i", 'j' => "j", 'k' => "k", 'l' => "l", 'm' => "m", 'n' => "n",
            'o' => "o", 'p' => "p", 'q' => "q", 'r' => "r", 's' => "s", 't' => "t", 'u' => "u",
            'v' => "v", 'w' => "w", 'x' => "x", 'y' => "y", 'z' => "z",
            _ => return None,
        };
        return Some(vec![letter]);
    }
    let opts = if idx + 1 < chars.len() {
        digraph_romaji(c, chars[idx + 1]).or_else(|| single_kana_romaji(c))
    } else {
        single_kana_romaji(c)
    }?;
    let mut leads: Vec<&'static str> = Vec::new();
    for &opt in opts {
        if let Some(first) = opt.get(0..1)
            && !leads.contains(&first)
        {
            leads.push(first);
        }
    }
    (!leads.is_empty()).then_some(leads)
}

fn digraph_romaji(a: char, b: char) -> Option<&'static [&'static str]> {
    Some(match (a, b) {
        ('ふ', 'ぁ') => &["fa"],
        ('ふ', 'ぃ') => &["fi"],
        ('ふ', 'ぇ') => &["fe"],
        ('ふ', 'ぉ') => &["fo"],
        ('ふ', 'ゅ') => &["fyu"],
        ('き', 'ゃ') => &["kya"],
        ('き', 'ゅ') => &["kyu"],
        ('き', 'ょ') => &["kyo"],
        ('し', 'ゃ') => &["sha", "sya"],
        ('し', 'ゅ') => &["shu", "syu"],
        ('し', 'ょ') => &["sho", "syo"],
        ('し', 'ぇ') => &["she", "sye"],
        ('ち', 'ゃ') => &["cha", "tya", "cya"],
        ('ち', 'ゅ') => &["chu", "tyu", "cyu"],
        ('ち', 'ょ') => &["cho", "tyo", "cyo"],
        ('ち', 'ぇ') => &["che", "tye", "cye"],
        ('に', 'ゃ') => &["nya"],
        ('に', 'ゅ') => &["nyu"],
        ('に', 'ょ') => &["nyo"],
        ('ひ', 'ゃ') => &["hya"],
        ('ひ', 'ゅ') => &["hyu"],
        ('ひ', 'ょ') => &["hyo"],
        ('み', 'ゃ') => &["mya"],
        ('み', 'ゅ') => &["myu"],
        ('み', 'ょ') => &["myo"],
        ('り', 'ゃ') => &["rya"],
        ('り', 'ゅ') => &["ryu"],
        ('り', 'ょ') => &["ryo"],
        ('ぎ', 'ゃ') => &["gya"],
        ('ぎ', 'ゅ') => &["gyu"],
        ('ぎ', 'ょ') => &["gyo"],
        ('じ', 'ゃ') => &["ja", "zya", "jya"],
        ('じ', 'ゅ') => &["ju", "zyu", "jyu"],
        ('じ', 'ょ') => &["jo", "zyo", "jyo"],
        ('じ', 'ぇ') => &["je", "zye", "jye"],
        ('び', 'ゃ') => &["bya"],
        ('び', 'ゅ') => &["byu"],
        ('び', 'ょ') => &["byo"],
        ('ぴ', 'ゃ') => &["pya"],
        ('ぴ', 'ゅ') => &["pyu"],
        ('ぴ', 'ょ') => &["pyo"],
        ('て', 'ぃ') => &["ti", "thi"],
        ('で', 'ぃ') => &["di", "dhi"],
        ('う', 'ぃ') => &["wi"],
        ('う', 'ぇ') => &["we"],
        ('う', 'ぉ') => &["wo"],
        ('ゔ', 'ぁ') => &["va"],
        ('ゔ', 'ぃ') => &["vi"],
        ('ゔ', 'ぇ') => &["ve"],
        ('ゔ', 'ぉ') => &["vo"],
        ('つ', 'ぁ') => &["tsa"],
        ('つ', 'ぃ') => &["tsi"],
        ('つ', 'ぇ') => &["tse"],
        ('つ', 'ぉ') => &["tso"],
        _ => return None,
    })
}

fn single_kana_romaji(c: char) -> Option<&'static [&'static str]> {
    Some(match c {
        'あ' => &["a"],
        'い' => &["i"],
        'う' => &["u"],
        'え' => &["e"],
        'お' => &["o"],
        'か' => &["ka", "ca"],
        'き' => &["ki"],
        'く' => &["ku", "cu"],
        'け' => &["ke"],
        'こ' => &["ko", "co"],
        'さ' => &["sa"],
        'し' => &["si", "shi", "ci"],
        'す' => &["su"],
        'せ' => &["se", "ce"],
        'そ' => &["so"],
        'た' => &["ta"],
        'ち' => &["ti", "chi"],
        'つ' => &["tu", "tsu"],
        'て' => &["te"],
        'と' => &["to"],
        'な' => &["na"],
        'に' => &["ni"],
        'ぬ' => &["nu"],
        'ね' => &["ne"],
        'の' => &["no"],
        'は' => &["ha"],
        'ひ' => &["hi"],
        'ふ' => &["fu", "hu"],
        'へ' => &["he"],
        'ほ' => &["ho"],
        'ま' => &["ma"],
        'み' => &["mi"],
        'む' => &["mu"],
        'め' => &["me"],
        'も' => &["mo"],
        'や' => &["ya"],
        'ゆ' => &["yu"],
        'よ' => &["yo"],
        'ら' => &["ra"],
        'り' => &["ri"],
        'る' => &["ru"],
        'れ' => &["re"],
        'ろ' => &["ro"],
        'わ' => &["wa"],
        'を' => &["wo"],
        'ん' => &["n"],
        'が' => &["ga"],
        'ぎ' => &["gi"],
        'ぐ' => &["gu"],
        'げ' => &["ge"],
        'ご' => &["go"],
        'ざ' => &["za"],
        'じ' => &["ji", "zi"],
        'ず' => &["zu"],
        'ぜ' => &["ze"],
        'ぞ' => &["zo"],
        'だ' => &["da"],
        'ぢ' => &["di"],
        'づ' => &["du"],
        'で' => &["de"],
        'ど' => &["do"],
        'ば' => &["ba"],
        'び' => &["bi"],
        'ぶ' => &["bu"],
        'べ' => &["be"],
        'ぼ' => &["bo"],
        'ぱ' => &["pa"],
        'ぴ' => &["pi"],
        'ぷ' => &["pu"],
        'ぺ' => &["pe"],
        'ぽ' => &["po"],
        'ゔ' => &["vu"],
        // Small kana in Japanese IME come from l-/x- keystrokes (e.g. hello -> へっぉ, apple -> あっｐぇ).
        'ぁ' => &["la", "xa"],
        'ぃ' => &["li", "xi"],
        'ぅ' => &["lu", "xu"],
        'ぇ' => &["le", "xe"],
        'ぉ' => &["lo", "xo"],
        'ゃ' => &["lya", "xya"],
        'ゅ' => &["lyu", "xyu"],
        'ょ' => &["lyo", "xyo"],
        'ー' => &["-"],
        _ => return None,
    })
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

fn parse_time_filter_ms(rest: &str, end_of_day: bool) -> Option<i64> {
    let low = rest.trim().to_ascii_lowercase();
    if low.is_empty() {
        return None;
    }
    if let Some(abs_ms) = parse_ymd_local_ms(&low, end_of_day) {
        return Some(abs_ms);
    }
    let delta_ms: i64 = match low.as_str() {
        "today" => 24 * 3_600 * 1_000,
        "yesterday" => 48 * 3_600 * 1_000,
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
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_changing_case_folds_before_another_character_keep_searchable_spans() {
        let matcher = KopipeMatcher::new("KK");
        assert_eq!(matcher.first_match_range("KK"), Some(0..6));
        assert_eq!(matcher.first_match_range("abc KK"), Some(4..6));
        assert_eq!(
            KopipeMatcher::new("K検索").first_match_range("🔎K検索"),
            Some(4..13)
        );
        assert_eq!(
            KopipeMatcher::new("ſeoul").first_match_range("Seoul"),
            Some(0..5)
        );
    }

    #[test]
    fn ascii_matches_keep_literal_and_reverse_ime_priority() {
        let text = "hexxo HEllo hello";
        // Reverse spellings use candidate order, even if a lower-priority match is earlier.
        let reverse = KopipeMatcher::new("へっぉ");
        assert_eq!(reverse.find_match_ranges(text), vec![6..11, 12..17]);
        for len in [64, 65] {
            let padded = format!("{}{text}", ".".repeat(len - text.len()));
            assert_eq!(reverse.first_match_range(&padded), Some(len - 11..len - 6));
        }
        assert_eq!(reverse.first_match_range("hexxo"), Some(0..5));
        assert_eq!(reverse.first_match_range("hello へっぉ"), Some(6..15));
        assert_eq!(KopipeMatcher::new("inn").first_match_range("in"), None);
        assert_eq!(KopipeMatcher::new("si").first_match_range("shi"), None);
    }

    #[test]
    fn case_insensitive_ranges_follow_the_original_utf8_boundaries() {
        // K shrinks and İ expands when lowercased. Together they also move later matches.
        let text = "Kİ HEllO 𐐀 hello";
        for matcher in [
            KopipeMatcher::with_romaji("hello", false),
            KopipeMatcher::new("へっぉ"),
        ] {
            assert_eq!(matcher.find_match_ranges(text), vec![6..11, 17..22]);
        }
        let plain = |query: &str, text: &str| {
            KopipeMatcher::with_romaji(query, false).first_match_range(text)
        };
        assert_eq!(plain("i", "İ"), None);
        assert_eq!(plain("i\u{307}", "İ"), Some(0..2));
        assert_eq!(plain("σ", "ΟΣ"), Some(2..4));
        assert_eq!(plain("k", "K"), Some(0..3));
        assert_eq!(plain("K", "k"), Some(0..1));
    }

    #[test]
    fn first_match_uses_text_order_and_respects_filters_and_romaji() {
        let text = "🗒 検索 error error";
        let matched = KopipeMatcher::new("app:zed error kensaku")
            .first_match_range(text)
            .unwrap();
        assert_eq!(&text[matched], "検索");
        assert!(KopipeMatcher::new("app:zed").first_match_range(text).is_none());
        assert!(KopipeMatcher::with_romaji("kensaku", false).first_match_range(text).is_none());
        let reverse = KopipeMatcher::new("へっぉ").first_match_range("🗒 hello").unwrap();
        assert_eq!(&"🗒 hello"[reverse], "hello");
    }

    #[test]
    fn romaji_matches_japanese_kanji_and_kana() {
        let cases = [
            ("nihongo", "日本語のテスト"),
            ("nihonngo", "日本語のテスト"),
            ("nihonn", "日本語のテスト"),
            ("niho", "日本語のテスト"),
            ("kensaku", "検索機能を実装する"),
            ("kennsaku", "検索機能を実装する"),
            ("kannji", "漢字を検索する"),
            ("kanji", "漢字を検索する"),
            ("shinnbunn", "新聞を読む"),
            ("kinyou", "金曜の打ち合わせ"),
            ("kinyoubi", "金曜日の打ち合わせ"),
            ("honyaku", "翻訳を確認"),
            ("konyakusya", "婚約者に連絡"),
            ("nyuuryoku", "入力の確認"),
            ("rireki", "クリップボード履歴"),
            ("kurippu", "クリップボード履歴"),
            ("shuuseipacchi", "修正パッチを適用"),
            ("toukyou", "東京タワー"),
            // Kunrei-shiki & direct Hiragana/Katakana romaji matching
            ("sosite", "そして次のステップへ"),
            ("soshite", "そして次のステップへ"),
            ("sosit", "そして次のステップへ"),
            ("sosi", "そして次のステップへ"),
            ("arigatou", "ありがとうございます"),
            ("yokatta", "よかったですね"),
            ("tyotto", "ちょっと待って"),
            ("chotto", "ちょっと待って"),
            ("tukau", "つかう方法"),
            ("tukau", "使う方法"),
            ("tizu", "地図を開く"),
            ("zikan", "時間を確認"),
            ("syasin", "写真を保存"),
            ("hutuu", "普通のテキスト"),
            ("ko-hi-", "おいしいコーヒー"),
            ("situmon", "質問があります"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected romaji query '{query}' to match '{text}'"
            );
            let ranges = matcher.find_match_ranges(text);
            assert!(
                !ranges.is_empty(),
                "expected non-empty match ranges for '{query}' in '{text}'"
            );
        }

        // Verify exact UTF-8 slice for `sosite` -> `そして`
        let m = KopipeMatcher::new("sosite");
        let text = "あれから、そして次へ";
        let ranges = m.find_match_ranges(text);
        assert_eq!(ranges.len(), 1);
        assert_eq!(&text[ranges[0].clone()], "そして");

        // Literal text further on does not hide the other spelling
        let text = "指示は side の下";
        let ranges = KopipeMatcher::new("si").find_match_ranges(text);
        assert_eq!(ranges.into_iter().map(|range| &text[range]).collect::<Vec<_>>(), ["指示", "si", "下"]);
        let marks = |query, text: &'static str| -> Vec<&str> {
            KopipeMatcher::new(query).find_match_ranges(text).into_iter().map(|range| &text[range]).collect()
        };
        assert_eq!(marks("の", "node と not の設定"), ["の"]);
        assert_eq!(marks("へっぉ", "hello の設定"), ["hello"]);
        assert_eq!(marks("１２がつ", "12月の予定、１２月の会議"), ["12月", "１２月"]);
    }

    #[test]
    fn yomigana_matches_japanese_kanji_and_mixed_queries() {
        let cases = [
            // Basic yomigana (Hiragana, Katakana, Halfwidth Katakana)
            ("ほぞん", "保存"),
            ("ほぞん", "写真を保存する"),
            ("ほぞん", "上書き保存"),
            ("ホゾン", "保存"),
            ("ﾎｿﾞﾝ", "保存"),
            // Incremental prefix typing
            ("ほ", "保存"),
            ("ほぞ", "保存"),
            ("けんさ", "検索機能を実装する"),
            ("にほん", "日本語のテスト"),
            ("しゃし", "写真を保存"),
            // Common vocabulary & compounds
            ("けんさく", "検索機能を実装する"),
            ("にほんご", "日本語のテスト"),
            ("にっぽんご", "日本語のテスト"),
            ("りれき", "クリップボード履歴"),
            ("かんじ", "漢字を検索する"),
            ("しゃしん", "写真を保存"),
            ("しんぶん", "新聞を読む"),
            ("とうきょう", "東京タワー"),
            ("おおさか", "大阪城"),
            ("しゅうせい", "修正パッチを適用"),
            ("つかう", "使う方法"),
            ("つかいかた", "使い方ガイド"),
            ("せってい", "設定を開く"),
            ("さくじょ", "削除する"),
            ("へんしゅう", "編集モード"),
            ("かくにん", "確認してください"),
            ("ぎじろく", "議事録を共有"),
            ("はりつけ", "貼り付け"),
            // Sokuon (っ) compounds
            ("いっしょ", "一緒に作業"),
            ("いっち", "一致する項目"),
            ("しゅっぱつ", "出発時刻"),
            ("しゅうせいぱっち", "修正パッチ"),
            // Syllabic nasal ん before vowels/y and n-row
            ("ほんや", "本屋に行く"),
            ("れんあい", "恋愛小説"),
            ("てんいん", "店員に聞く"),
            ("かんい", "簡易モード"),
            ("きんようび", "金曜日の会議"),
            ("あんない", "案内メール"),
            ("ぼたんゆき", "ボタン雪"),
            // Irregular / jukujikun / noma / づ / ぢ
            ("きょう", "今日の予定"),
            ("あした", "明日の会議"),
            ("きのう", "昨日のメモ"),
            ("ともだち", "友達に送る"),
            ("みずきなな", "水樹奈々"),
            ("つづく", "続く処理"),
            ("はなぢ", "鼻血が出た"),
            // Mixed Kanji/ASCII/Katakana + yomigana queries
            ("ほぞんする", "保存する"),
            ("写真をほぞん", "写真を保存する"),
            ("保存ほうほう", "保存方法を確認"),
            ("ほぞん.txt", "保存.txt"),
            ("rustでほぞん", "Rustで保存"),
            ("でーたほぞん", "データ保存"),
            ("ふぁいるほぞん", "ファイル保存"),
            ("Kほぞん", "🔎K保存"),
            // Multi-term yomigana
            ("ほぞん けんさく", "検索結果を保存する"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected yomigana query '{query}' to match '{text}'"
            );
            let ranges = matcher.find_match_ranges(text);
            assert!(
                !ranges.is_empty(),
                "expected non-empty match ranges for '{query}' in '{text}'"
            );
        }

        // Exact highlight ranges and text-order preservation across Kanji + Kana
        let m = KopipeMatcher::new("ほぞん");
        let text = "保存とほぞんとホゾン";
        let slices: Vec<&str> = m
            .find_match_ranges(text)
            .into_iter()
            .map(|r| &text[r])
            .collect();
        assert_eq!(slices, vec!["保存", "ほぞん", "ホゾン"]);

        let rev_text = "ほぞんと保存";
        let rev_slices: Vec<&str> = m
            .find_match_ranges(rev_text)
            .into_iter()
            .map(|r| &rev_text[r])
            .collect();
        assert_eq!(rev_slices, vec!["ほぞん", "保存"]);

        // Pure-kana yomigana prefers Japanese Kanji/Kana over ASCII spelling
        let mixed_ascii = "hozon 保存";
        let first = m.first_match_range(mixed_ascii).unwrap();
        assert_eq!(&mixed_ascii[first], "保存");

        let mixed_kana = "hozon ほぞん";
        let first = m.first_match_range(mixed_kana).unwrap();
        assert_eq!(&mixed_kana[first], "ほぞん");

        // Reject partial-kana false positives, Chinese Pinyin bleed, and romaji=false
        assert!(!KopipeMatcher::new("かん").matches_text("蟹"));
        assert!(!KopipeMatcher::new("かん").matches_text("かに"));
        assert!(!KopipeMatcher::new("ほぞん").matches_text("ほぞに"));
        assert!(!KopipeMatcher::new("せっ").matches_text("説明"));
        assert!(!KopipeMatcher::new("おおさか").matches_text("東京タワー"));
        assert!(!KopipeMatcher::new("めい").matches_text("美しい"));
        assert!(!KopipeMatcher::with_romaji("ほぞん", false).matches_text("保存"));
        assert!(KopipeMatcher::with_romaji("ほぞん", false).matches_text("ホゾン"));
    }

    #[test]
    fn pinyin_matches_chinese_hanzi() {
        let cases = [
            ("zhongwen", "中文搜索测试"),
            ("zw", "中文搜索测试"),
            ("sousuo", "中文搜索测试"),
            ("jiantieban", "剪贴板管理器"),
            ("jianqieban", "剪切板管理器"),
            ("beijing", "北京欢迎你"),
            ("zhg", "中国"),
            ("tiaozheng", "調整大小"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected pinyin query '{query}' to match '{text}'"
            );
        }
    }

    #[test]
    fn only_separated_pinyin_is_joined() {
        for (composing, joined) in [
            ("zh o", "zho"),
            ("zhong w e", "zhongwe"),
            ("中文shu ru", "中文shuru"),
            ("xi '", "xi"),
            ("xi ' an", "xian"),
            ("g i t", "git"),
            ("gi't", "git"),
            ("j son", "json"),
            ("i P hon e", "iPhone"),
            ("main ta i n", "maintain"),
            ("xi ton", "xiton"),
            ("er zi", "erzi"),
            // Someone has picked 西 already
            ("西' an", "西an"),
            ("lu\u{2006}xing", "luxing"),
        ] {
            assert_eq!(join_pinyin(composing), joined);
        }
        for words in ["ice cream", "main menu", "sign in", "New York", "Hong Kong", "vitamin C", "検索 設定", "けんさく せってい", "검색 어"] {
            assert_eq!(join_pinyin(words), words);
        }
    }

    #[test]
    fn chinese_matches_what_is_typed_so_far() {
        let cases = [
            ("剪贴板", "剪貼板管理"),
            ("剪貼板", "剪贴板管理器"),
            ("設定", "设定完成"),
            ("历史记录", "歷史記錄"),
            // Regions use different characters here
            ("账号", "帳號設定"),
            ("计划", "計畫表"),
            ("計劃", "计划表"),
            ("随着", "隨著時間"),
            ("坐标", "座標"),
            // Pinyin as input methods show and write it
            ("xi'an", "西安市"),
            ("lüse", "绿色主题"),
            ("celue", "安全策略"),
            ("celve", "安全策略"),
            ("安全celue", "安全策略"),
            ("策lue", "安全策略"),
            ("aicelue2025.md", "ＡＩ策略2025.md"),
            // Zhuyin before the conversion, incomplete, and partly converted
            ("ㄙㄡㄙㄨㄛˇ", "中文搜索测试"),
            ("ㄓㄨㄥㄨ", "中文輸入"),
            ("中ㄨㄣ", "中文輸入"),
            ("git儲ㄘㄨㄣ", "Git儲存庫"),
            // The input method has picked another character with the same sound so far
            ("近ㄓ", "進展"),
            ("所非ㄧㄚ", "索菲亞"),
            ("ㄐㄧㄢˇㄊㄧㄝㄅㄨˋ", "剪貼簿"),
            ("ㄉㄧㄢˋㄋㄠˇ", "電腦"),
            ("ㄒㄩㄣˊ", "搜尋"),
            ("ㄕˋ", "是"),
            ("ㄌㄩˋㄙㄜˋ", "綠色"),
            ("ㄊㄧㄠˊㄓㄥˇ", "調整"),
            ("ㄊㄨㄛㄧˋ", "拖曳"),
            ("ㄕㄜˊㄇㄛ˙", "什麼"),
            ("ㄅㄆ", "注音ㄅㄆㄇ"),
            // The same keys without an input method. The space bar is the first tone.
            ("5j/ jp6", "中文輸入"),
            ("5j/ j", "中文輸入"),
            ("ru03wu, 1j4", "剪貼簿"),
            ("u4n7", "意思"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(matcher.matches_text(text), "expected '{query}' to match '{text}'");
            assert!(!matcher.find_match_ranges(text).is_empty(), "expected a range for '{query}' in '{text}'");
        }
        let text = "選擇中文輸入";
        assert_eq!(&text[KopipeMatcher::new("5j/ jp6").first_match_range(text).unwrap()], "中文");
        for (query, text) in [
            // Other words in Japanese
            ("机", "機能"),
            ("現像", "現象"),
            ("ㄓㄨㄥㄨㄣˊ", "中間"),
            ("近ㄓ", "近代"),
            ("近", "進展"),
            // One syllable of Zhuyin keys is too short: ㄩㄣˋ and ㄅㄢ
            ("mp4", "運動"),
            ("10", "班"),
            // So are three keys, or the start of a longer text
            ("m4a", "域名"),
            ("5 1", "识别"),
            ("vm u", "需要"),
            // An English word does not lose its apostrophe
            ("'", "中文"),
            ("i'm", "いま"),
            ("'a", "暗号化"),
            ("he's", "合适"),
            // Nor does it match with the ü of pinyin
            ("value", "Valve の設定"),
            ("clue", "安全策略"),
            ("nu", "女生"),
        ] {
            assert!(!KopipeMatcher::new(query).matches_text(text), "'{query}' must not match '{text}'");
        }
        assert!(KopipeMatcher::with_romaji("剪贴板", false).matches_text("剪貼板"));
        assert!(!KopipeMatcher::with_romaji("ㄓㄨㄥㄨㄣˊ", false).matches_text("中文"));
    }

    #[test]
    fn korean_matches_what_is_typed_so_far() {
        let nfd = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}";
        let find = |query: &str, text: &str| {
            KopipeMatcher::with_romaji(query, false).first_match_range(text).map(|range| text[range].to_string())
        };
        for (query, text, found) in [
            // An input method completes a syllable only when the next one starts
            ("거", "한국어 검색", "검"),
            ("검ㅅ", "한국어 검색", "검색"),
            ("검새", "한국어 검색", "검색"),
            ("한", "하나", "하나"),
            ("클립볻", "클립보드", "클립보드"),
            ("값ㅇ", "값있는", "값있"),
            // First consonants. ㄳ is what ㄱ and ㅅ look like while composing.
            ("ㄱㅅ", "한국어 검색", "검색"),
            ("ㄳ", "한국어 검색", "검색"),
            ("ㅋㄹㅂㄷ", "클립보드 관리자", "클립보드"),
            ("클립보드관리자", "클립보드 관리자", "클립보드 관리자"),
            ("Git저장", "git 저장소", "git 저장"),
            // File names from a Mac
            ("한글", nfd, nfd),
            (nfd, "한글 문서", "한글"),
        ] {
            assert_eq!(find(query, text).as_deref(), Some(found), "'{query}' in '{text}'");
        }
        for (query, text) in [("검색", "검사"), ("검ㅅ", "검토"), ("ㄱㅅ", "관리자"), ("거", "고"), ("각", "가다")] {
            assert_eq!(find(query, text), None, "'{query}' in '{text}'");
        }
    }

    #[test]
    fn latin_letters_match_korean_hangul() {
        let cases = [
            // Keys without the Korean input method
            ("rjator", "한국어 검색"),
            ("rjato", "한국어 검색"),
            ("Rkaqkr", "깜박임"),
            ("gitwjwkdth", "Git저장소"),
            // Official romanization
            ("hangugeo", "한국어 검색 테스트"),
            ("hangukeo", "한국어 검색 테스트"),
            ("geomsa", "한국어 검색 테스트"),
            ("annyeong", "안녕하세요 반갑습니다"),
            ("seoul", "서울특별시"),
            ("keullipbodeu", "클립보드 관리자"),
            ("hapdeok", "합덕"),
            ("wolgot", "월곶"),
            ("beotkkot", "벚꽃"),
            ("daegwallyeong", "대관령"),
            ("baengma", "백마"),
            ("jongno", "종로"),
            ("wangsimni", "왕십리"),
            ("byeollae", "별내"),
            ("silla", "신라"),
            ("haedoji", "해돋이"),
            ("gachi", "같이"),
            ("joko", "좋고"),
            ("jok", "좋고"),
            ("manta", "많다"),
            ("silta", "싫다"),
            ("nota", "놓다"),
            ("japyeo", "잡혀"),
            ("nachi", "낳지"),
            ("mukho", "묵호"),
            ("jiphyeonjeon", "집현전"),
            ("gamsahamnida", "감사합니다"),
            ("mongnok", "목록"),
            ("ilgi", "읽기 전용"),
            ("anjaseo", "앉아서"),
            // Other common spellings
            ("gumsaek", "한국어 검색"),
            ("kimchi", "김치찌개"),
            ("busan", "부산"),
            ("pusan", "부산"),
            ("manhi", "많이"),
            ("eobseoyo", "없어요"),
            ("silheoyo", "싫어요"),
            ("gwaenchanha", "괜찮아요"),
            // Before a vowel, the last letter sounds different
            ("pair", "파일을"),
            ("guji", "굳이"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(matcher.matches_text(text), "expected '{query}' to match '{text}'");
            assert!(!KopipeMatcher::with_romaji(query, false).matches_text(text));
        }
        // The n is part of 니.
        let text = "감사합니다";
        assert_eq!(&text[KopipeMatcher::new("gamsahamn").first_match_range(text).unwrap()], "감사합니");
        for (query, text) in [
            ("run", "다른 이름"),
            ("go", "해"),
            ("port", "폴더"),
            ("pair", "파일 선택"),
            ("hash", "선택하세요"),
            ("char", "잘못된"),
            ("busan", "서울특별시"),
            ("rjator", "검사"),
        ] {
            assert!(!KopipeMatcher::new(query).matches_text(text), "'{query}' must not match '{text}'");
        }
    }

    #[test]
    fn repeated_korean_syllables_do_not_take_forever() {
        // With two ways to read the same letters, the time doubles with every syllable.
        for syllable in ('가'..='힣').filter(|ch| (*ch as u32 - 0xAC00) % 588 < 28) {
            let text = syllable.to_string().repeat(40);
            let letters = &hangul::latin(&text)[1];
            let letters = &letters[..letters.len().min(60)];
            assert!(KopipeMatcher::new(letters).matches_text(&text), "{letters}");
            assert!(!KopipeMatcher::new(&format!("{letters}x")).matches_text(&text), "{letters}");
        }
    }

    #[test]
    fn repeated_chinese_syllables_do_not_take_forever() {
        for (syllable, ch) in [("a", "啊"), ("h", "哈"), ("ha", "哈"), ("ｈ", "行")] {
            let (typed, text) = (syllable.repeat(30), ch.repeat(30));
            assert_eq!(KopipeMatcher::new(&typed).first_match_range(&text), Some(0..text.len()), "{typed}");
            assert!(!KopipeMatcher::new(&format!("{typed}q")).matches_text(&text), "{typed}");
        }
        assert!(!KopipeMatcher::new("aaaaaa").matches_text("啊 aaaa"));
        for (query, text) in [("niubi666666", "牛逼666666"), ("哈哈哈哈哈xiao", "哈哈哈哈哈笑死"), ("100000nin", "100000人")] {
            assert!(KopipeMatcher::new(query).matches_text(text), "{query}");
        }
    }

    #[test]
    fn a_long_pasted_query_finds_itself() {
        for (part, end) in [("kopipe", "."), ("ㅋ", "ㅎ")] {
            let token = part.repeat(20_000) + end;
            let text = format!("日本語 {}{token}", part.repeat(100_000));
            assert_eq!(KopipeMatcher::new(&token).first_match_range(&text), Some(text.len() - token.len()..text.len()));
        }
    }

    #[test]
    fn unfinished_kana_match_like_the_letters_typed_for_them() {
        for (query, text) in [
            ("ｋ", "検索機能"),
            ("けんｓ", "検索機能"),
            ("けんさｋ", "検索機能"),
            ("けんさk", "検索機能"),
            ("けんさｋ", "けんさくする"),
            ("けっｋ", "結果を見る"),
            ("ほんｙ", "翻訳する"),
            ("写真をほｚ", "写真を保存する"),
            ("しｚ", "指示を出す"),
            ("いっｔｙ", "一直線"),
            ("ｓｙ", "主役"),
            ("３じｈ", "３時半から"),
            ("だい１ｋ", "第1回"),
            ("１５ｈ", "15分後"),
            ("１２がつ", "12月の会議"),
            ("第１回お知らせ", "第1回お知らせ"),
            ("ＡＩのほん", "AIの本"),
            ("がめんＡ", "画面Ａを開く"),
            ("お嬢様ｇ", "お嬢様学校"),
        ] {
            assert!(KopipeMatcher::new(query).matches_text(text), "expected '{query}' to match '{text}'");
        }
        assert!(!KopipeMatcher::new("けんさｔ").matches_text("検索機能"));
    }

    #[test]
    fn ime_nn_normalization_does_not_false_match_english_words() {
        assert!(!KopipeMatcher::new("inn").matches_text("in the box"));
        assert!(KopipeMatcher::new("connect").matches_text("connect to server"));
        assert!(KopipeMatcher::new("pinned").matches_text("Pinned item"));
    }

    #[test]
    fn matches_english_case_insensitively_and_multi_term() {
        let matcher = KopipeMatcher::new("atuin sync");
        assert!(matcher.matches_text("Atuin-inspired Sync architecture"));
        assert!(!matcher.matches_text("Atuin only"));
    }

    #[test]
    fn rejects_non_matching_romaji() {
        let matcher = KopipeMatcher::new("osaka");
        assert!(!matcher.matches_text("東京タワー"));
        assert!(!KopipeMatcher::new("busan").matches_text("서울특별시"));
    }

    #[test]
    fn filters_by_character_length_syntax() {
        let long_only = KopipeMatcher::new("len:>10 rust");
        assert!(long_only.matches_text("rust clipboard manager"));
        assert!(!long_only.matches_text("rust cli"));

        let short_only = KopipeMatcher::new("len:<=5");
        assert!(short_only.matches_text("hello"));
        assert!(!short_only.matches_text("hello world"));
    }

    #[test]
    fn filters_by_host_syntax_case_insensitively_and_combines_with_terms() {
        let field = |hostname: &'static str, app: &'static str, text: &'static str| HistoryFields {
            text_content: Some(text),
            link_title: None,
            link_description: None,
            source_app: Some(app),
            source_title: None,
            hostname,
            kind: ContentKind::Text,
            use_count: 1,
            last_used_at_ms: 1_700_000_000_000,
            pinned: false,
        };

        let omarchy = field("omarchy", "foot", "cargo test --workspace");
        let omatop = field("Omatop-Laptop", "ghostty", "cargo test --workspace");

        let only_omarchy = KopipeMatcher::new("host:omarchy");
        assert!(!only_omarchy.is_empty());
        assert!(only_omarchy.matches_fields(omarchy));
        assert!(!only_omarchy.matches_fields(omatop));
        assert!(only_omarchy.first_match_range("omarchy").is_none());

        let combined = KopipeMatcher::new("host:omatop app:ghostty cargo");
        assert!(combined.matches_fields(omatop));
        assert!(!combined.matches_fields(omarchy));

        // Partial prefix `host:` with no value does not panic or filter out items accidentally.
        let empty_host = KopipeMatcher::new("host:");
        assert!(!empty_host.is_empty());
        assert!(!empty_host.matches_fields(omarchy));
    }

    #[test]
    fn hiragana_and_katakana_find_each_other() {
        for romaji in [true, false] {
            let find = |query, text| KopipeMatcher::with_romaji(query, romaji).find_match_ranges(text);
            assert_eq!(find("すまほ", "新しいスマホ、すまほ"), vec![9..18, 21..30]);
            assert_eq!(find("スマホ", "すまほとスマホ"), vec![0..9, 12..21]);
            assert_eq!(find("でーた移行", "データ移行"), vec![0..15]);
            assert_eq!(find("ゔぃ", "ヴィ"), vec![0..6]);
            assert!(find("すまほ", "スマート").is_empty());
            // A folded match keeps its place after characters that change width.
            assert_eq!(find("すまほ", "İスマホ"), vec![2..11]);
        }
    }

    #[test]
    fn respects_romaji_search_disabled_flag() {
        let plain = KopipeMatcher::with_romaji("kensaku", false);
        assert!(!plain.matches_text("検索機能を実装する"));
        assert!(plain.matches_text("Kensaku engine"));
    }

    #[test]
    fn reverse_kana_query_matches_english_text() {
        let cases = [
            ("ふぃね", "Everything is fine"),
            ("フィネ", "Everything is fine"),
            ("へっぉ", "Hello, world!"),
            ("ヘッォ", "Hello, world!"),
            ("あっｐぇ", "Apple Silicon"),
            ("ごおｇぇ", "https://google.com"),
            ("かｒご", "cargo test --workspace"),
            ("こぴぺ", "kopipe clipboard manager"),
            ("ぎｔふｂ", "https://github.com/Kairi/kopipe"),
            ("でｐぉｙ", "deploy to production"),
            ("てｓｔ", "Run unit tests"),
            ("るｓｔ", "Written in Rust"),
            ("ちぇｃｋ", "cargo check"),
            ("しぇっｌ", "shell history"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected reverse-kana query '{query}' to match '{text}'"
            );
        }
        assert!(!KopipeMatcher::new("ふぃね").matches_text("hello world"));
        assert!(!KopipeMatcher::with_romaji("ふぃね", false).matches_text("fine"));
    }

    #[test]
    fn one_letter_is_not_converted_back_to_latin() {
        for query in ["ㄱ", "ㅁ", "あ", "啊"] {
            assert!(!KopipeMatcher::new(query).matches_text("omarchy"), "'{query}'");
        }
        assert!(KopipeMatcher::new("ａ").matches_text("omarchy"));
    }

    #[test]
    fn reverse_korean_and_chinese_queries_match_english_text() {
        // Korean 2-Beolsik QWERTY IME-on typos -> English
        let ko_qwerty_cases = [
            ("ㅗ디ㅣㅐ", "Hello, world!"),
            ("랴ㅜㄷ", "Everything is fine"),
            ("햣ㅗㅕㅠ", "https://github.com/Kairi/kopipe"),
            ("견ㅅ", "Written in Rust"),
            ("ㅊㅁㄱ해", "cargo test --workspace"),
            ("ㅇ데ㅣㅐㅛ", "deploy to production"),
            ("해ㅐ히ㄷ", "https://google.com"),
            ("ㅁㅔㅔㅣㄷ", "Apple Silicon"),
            ("ㅅㄷㄴㅅ", "Run unit tests"),
            ("ㅏㅐㅔㅑㅔㄷ", "kopipe clipboard manager"),
            // Korean Hangul -> Revised Romanization English text
            ("서울", "Welcome to Seoul"),
            ("한글", "Hangeul support"),
        ];
        for (query, text) in ko_qwerty_cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected reverse-Korean query '{query}' to match '{text}'"
            );
        }

        // Chinese Hanzi -> Pinyin & mixed Hanzi+Latin IME-on typos -> English
        let zh_cases = [
            ("北京", "Beijing 2026"),
            ("上海", "Shanghai office"),
            ("中文", "Zhongwen search"),
            ("和llo", "Hello, world!"),
            ("git胡b", "https://github.com/Kairi/kopipe"),
            ("润", "run cargo test"),
            ("品", "pin clipboard item"),
            // Taiwan Bopomofo/Zhuyin QWERTY IME-on typos -> English
            ("ㄘㄍㄠㄠㄟ", "Hello, world!"),
            ("ㄑㄛㄙㄍ", "Everything is fine"),
            ("ㄕㄛㄔㄘㄧㄖ", "https://github.com/Kairi/kopipe"),
            ("ㄐㄧㄋㄔ", "Written in Rust"),
        ];
        for (query, text) in zh_cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected reverse-Chinese query '{query}' to match '{text}'"
            );
        }

        assert!(!KopipeMatcher::new("ㅗ디ㅣㅐ").matches_text("cargo test"));
        assert!(!KopipeMatcher::new("北京").matches_text("Tokyo"));
        assert!(!KopipeMatcher::with_romaji("ㅗ디ㅣㅐ", false).matches_text("hello"));
    }

    #[test]
    fn date_filters_follow_the_local_day() {
        const HOUR: i64 = 3_600_000;
        // 2026-12-20 08:00 in Tokyo is 2026-12-19 23:00 UTC.
        let morning = 1_797_721_200_000;
        let start = parse_ymd_ms("2026-12-20", false, 9 * HOUR).unwrap();
        let end = parse_ymd_ms("2026-12-20", true, 9 * HOUR).unwrap();
        assert_eq!(start, morning - 8 * HOUR);
        assert_eq!(end, start + 24 * HOUR - 1);
    }

    #[test]
    fn supports_date_range_and_dir_filters() {
        let dec20 = parse_ymd_ms("2026-12-20", false, 0).unwrap();
        let dec22 = parse_ymd_ms("2026-12-22", false, 0).unwrap();

        let after_m = KopipeMatcher::new("after:2026-12-21");
        assert!(!after_m.matches_timestamp(Some(dec20)));
        assert!(after_m.matches_timestamp(Some(dec22)));

        let before_m = KopipeMatcher::new("before:2026-12-20");
        assert!(before_m.matches_timestamp(Some(dec20)));
        assert!(!before_m.matches_timestamp(Some(dec22)));

        let shell_m = KopipeMatcher::new("dir:kopipe cargo");
        assert!(shell_m.matches_shell_entry(
            "cargo test",
            "zsh",
            Some("/home/kairi/kopipe"),
            Some(dec22),
        ));
        assert!(!shell_m.matches_shell_entry(
            "cargo test",
            "zsh",
            Some("/home/kairi/other"),
            Some(dec22),
        ));
        assert!(!shell_m.matches_shell_entry("cargo test", "zsh", None, Some(dec22)));
        // The popup writes a folder with spaces this way.
        assert!(KopipeMatcher::new("dir:myproject").matches_dir(Some("/srv/my project")));
    }
}
