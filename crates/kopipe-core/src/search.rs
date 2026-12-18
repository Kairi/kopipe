use crate::model::HistoryItem;
use ib_matcher::matcher::{IbMatcher, RomajiMatchConfig};
use std::sync::LazyLock;

static ROMAJI_CONFIG: LazyLock<RomajiMatchConfig<'static>> = LazyLock::new(|| {
    RomajiMatchConfig::builder()
        .case_insensitive(true)
        .partial_word(true)
        .allow_partial_pattern(true)
        .build()
});

/// Pre-warm the embedded Japanese romaji dictionary (e.g. on background thread at startup).
pub fn warm_romaji_dictionary() {
    let _ = &*ROMAJI_CONFIG;
}

struct TermQuery {
    raw: String,
    ime_nn_alt: Option<String>,
}

impl TermQuery {
    fn new(term: &str) -> Self {
        let ime_nn_alt = normalize_japanese_ime_nn(term);
        Self {
            raw: term.to_string(),
            ime_nn_alt,
        }
    }

    fn build_matcher(pattern: &str) -> IbMatcher<'_> {
        IbMatcher::builder(pattern)
            .romaji(ROMAJI_CONFIG.shallow_clone())
            .is_pattern_partial(true)
            .build()
    }

    fn is_match(&self, haystack: &str) -> bool {
        if Self::build_matcher(&self.raw).is_match(haystack) {
            return true;
        }
        if let Some(alt) = self.ime_nn_alt.as_deref()
            && haystack.chars().any(|c| !c.is_ascii())
        {
            return Self::build_matcher(alt).is_match(haystack);
        }
        false
    }

    fn find_start(&self, haystack: &str) -> Option<usize> {
        if let Some(m) = Self::build_matcher(&self.raw).find(haystack) {
            return Some(m.start());
        }
        if let Some(alt) = self.ime_nn_alt.as_deref()
            && haystack.chars().any(|c| !c.is_ascii())
        {
            return Self::build_matcher(alt).find(haystack).map(|m| m.start());
        }
        None
    }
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

/// Multi-term incremental search matcher with Japanese Romaji -> Kanji/Kana support.
pub struct KopipeMatcher {
    terms: Vec<TermQuery>,
}

impl KopipeMatcher {
    pub fn new(query: &str) -> Self {
        let terms = query
            .split_whitespace()
            .filter(|t| !t.is_empty())
            .map(TermQuery::new)
            .collect();
        Self { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn matches_text(&self, haystack: &str) -> bool {
        if self.terms.is_empty() {
            return true;
        }
        self.terms.iter().all(|m| m.is_match(haystack))
    }

    pub fn matches_item(&self, item: &HistoryItem) -> bool {
        if self.terms.is_empty() {
            return true;
        }
        self.terms.iter().all(|matcher| {
            item.text_content
                .as_deref()
                .is_some_and(|t| matcher.is_match(t))
                || item
                    .source_app
                    .as_deref()
                    .is_some_and(|a| matcher.is_match(a))
                || item
                    .source_title
                    .as_deref()
                    .is_some_and(|t| matcher.is_match(t))
                || matcher.is_match(item.hostname.as_str())
                || matcher.is_match(item.kind.label())
        })
    }

    /// Higher score sorts earlier. Combines pinned boost, text-start match boost,
    /// frecency (`use_count`), and recency (`last_used_at_ms`).
    pub fn score_item(&self, item: &HistoryItem) -> i64 {
        let mut score: i64 = item.last_used_at_ms / 1_000;
        score += (item.use_count.min(100) as i64) * 300;
        if item.pinned {
            score += 3_600 * 24;
        }
        if let Some(first) = self.terms.first()
            && let Some(text) = item.text_content.as_deref()
            && let Some(pos) = first.find_start(text)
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
            ("rireki", "クリップボード履歴"),
            ("kurippu", "クリップボード履歴"),
            ("shuuseipacchi", "修正パッチを適用"),
            ("toukyou", "東京タワー"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected romaji query '{query}' to match '{text}'"
            );
        }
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
    }
}
