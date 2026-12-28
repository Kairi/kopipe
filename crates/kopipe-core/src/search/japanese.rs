use super::{KANA_ROMANIZER, chinese, hangul, is_han};
use ib_matcher::pinyin::PinyinNotation;

pub(super) fn contains_kana(s: &str) -> bool {
    s.chars().any(|c| {
        let u = c as u32;
        (0x3041..=0x3096).contains(&u) || (0x30A1..=0x30F6).contains(&u) || c == 'ー'
    })
}

pub(super) fn contains_kana_letter(s: &str) -> bool {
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
pub(super) fn kana_reading_pattern(term: &str) -> Option<(String, bool)> {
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
pub(super) fn unfinished_romaji(term: &str) -> Vec<String> {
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
pub(super) fn half_width(ch: char) -> char {
    match ch {
        '！'..='～' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
        _ => ch,
    }
}

/// Lowercase text in which すまほ and スマホ are the same word.
pub(super) fn fold_search_text(text: &str) -> String {
    // One character at a time, as in `find_case_insensitive_range`. A whole word ends in another Greek sigma.
    text.chars().flat_map(char::to_lowercase).map(normalize_kana_char).collect()
}

/// Both scripts take three bytes per character, so this keeps byte offsets.
pub(super) fn normalize_kana_char(c: char) -> char {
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
pub(super) fn find_kana_romaji_match(haystack: &str, pat_lower: &str) -> Option<std::ops::Range<usize>> {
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
pub(super) fn normalize_japanese_romaji_alt(term: &str) -> Option<String> {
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
pub(super) fn normalize_japanese_ime_nn(term: &str) -> Option<String> {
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
pub(super) fn reverse_cjk_to_latin_candidates(term: &str) -> Vec<String> {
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
pub(super) fn kana_to_romaji_candidates(term: &str) -> Vec<String> {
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

