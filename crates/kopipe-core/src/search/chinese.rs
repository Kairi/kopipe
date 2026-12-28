//! Finds Chinese text from pinyin, from Zhuyin and from the other script (simplified or traditional).
use super::half_width;
use ib_matcher::pinyin::{PinyinData, PinyinNotation};
use ib_matcher::unicode::case::CharCaseExt;
use std::ops::Range;
use std::sync::LazyLock;

pub(super) static PINYIN: LazyLock<PinyinData> = LazyLock::new(|| PinyinData::new(PinyinNotation::Ascii));

const FIRST_HAN: u32 = 0x3400;
const LAST_HAN: u32 = 0x9FFF;

pub(super) fn is_han(ch: char) -> bool {
    (FIRST_HAN..=LAST_HAN).contains(&(ch as u32))
}

/// The simplified form of a character. Every pair has three bytes on both sides, so offsets stay valid.
pub(super) fn simplified(ch: char) -> char {
    static FORMS: LazyLock<Vec<char>> = LazyLock::new(|| {
        let mut forms: Vec<char> = (FIRST_HAN..=LAST_HAN).filter_map(char::from_u32).collect();
        let pairs = include_str!("simplified.txt").lines().filter(|line| !line.starts_with('#'));
        for pair in pairs.flat_map(|line| line.split(' ')) {
            let mut pair = pair.chars();
            if let (Some(traditional), Some(simplified)) = (pair.next(), pair.next()) {
                forms[(traditional as u32 - FIRST_HAN) as usize] = simplified;
            }
        }
        forms
    });
    if is_han(ch) { FORMS[(ch as u32 - FIRST_HAN) as usize] } else { ch }
}

/// Zhuyin letters and tone marks with their keys on the standard keyboard in Taiwan.
/// The space bar ends a syllable in the first tone.
const LETTERS: &str = "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦㄧㄨㄩˊˇˋ˙ˉ";
const KEYS: &str = "1qaz2wsxedcrfv5tgbyhn8ik,9ol.0p;/-ujm6347 ";
const TONES: [char; 5] = ['ˊ', 'ˇ', 'ˋ', '˙', 'ˉ'];

fn is_zhuyin(ch: char) -> bool {
    ('ㄅ'..='ㄩ').contains(&ch)
}

/// Latin text that someone may mean with Zhuyin, such as `hello` for `ㄘㄍㄠㄠㄟ`.
pub(super) fn zhuyin_to_keys(term: &str) -> Option<String> {
    let key = |ch| LETTERS.chars().zip(KEYS.chars()).find_map(|(letter, key)| (letter == ch).then_some(key));
    term.contains(is_zhuyin).then(|| term.chars().map(|ch| key(ch).unwrap_or(ch).to_ascii_lowercase()).collect())
}

/// `zhong` -> `ㄓㄨㄥ`
fn zhuyin(pinyin: &str) -> Option<String> {
    const INITIALS: [(&str, char); 21] = [
        ("zh", 'ㄓ'), ("ch", 'ㄔ'), ("sh", 'ㄕ'), ("b", 'ㄅ'), ("p", 'ㄆ'), ("m", 'ㄇ'), ("f", 'ㄈ'), ("d", 'ㄉ'),
        ("t", 'ㄊ'), ("n", 'ㄋ'), ("l", 'ㄌ'), ("g", 'ㄍ'), ("k", 'ㄎ'), ("h", 'ㄏ'), ("j", 'ㄐ'), ("q", 'ㄑ'),
        ("x", 'ㄒ'), ("r", 'ㄖ'), ("z", 'ㄗ'), ("c", 'ㄘ'), ("s", 'ㄙ'),
    ];
    const FINALS: [(&str, &str); 59] = [
        ("a", "ㄚ"), ("o", "ㄛ"), ("e", "ㄜ"), ("ai", "ㄞ"), ("ei", "ㄟ"), ("ao", "ㄠ"), ("ou", "ㄡ"), ("an", "ㄢ"),
        ("en", "ㄣ"), ("ang", "ㄤ"), ("eng", "ㄥ"), ("er", "ㄦ"),
        ("i", "ㄧ"), ("ia", "ㄧㄚ"), ("ie", "ㄧㄝ"), ("iao", "ㄧㄠ"), ("iu", "ㄧㄡ"), ("ian", "ㄧㄢ"), ("in", "ㄧㄣ"),
        ("iang", "ㄧㄤ"), ("ing", "ㄧㄥ"), ("iong", "ㄩㄥ"),
        ("u", "ㄨ"), ("ua", "ㄨㄚ"), ("uo", "ㄨㄛ"), ("uai", "ㄨㄞ"), ("ui", "ㄨㄟ"), ("uan", "ㄨㄢ"), ("un", "ㄨㄣ"),
        ("uang", "ㄨㄤ"), ("ong", "ㄨㄥ"),
        ("v", "ㄩ"), ("ve", "ㄩㄝ"), ("van", "ㄩㄢ"), ("vn", "ㄩㄣ"),
        ("yi", "ㄧ"), ("ya", "ㄧㄚ"), ("yo", "ㄧㄛ"), ("ye", "ㄧㄝ"), ("yao", "ㄧㄠ"), ("you", "ㄧㄡ"), ("yan", "ㄧㄢ"),
        ("yin", "ㄧㄣ"), ("yang", "ㄧㄤ"), ("ying", "ㄧㄥ"), ("yong", "ㄩㄥ"),
        ("yu", "ㄩ"), ("yue", "ㄩㄝ"), ("yuan", "ㄩㄢ"), ("yun", "ㄩㄣ"),
        ("wu", "ㄨ"), ("wa", "ㄨㄚ"), ("wo", "ㄨㄛ"), ("wai", "ㄨㄞ"), ("wei", "ㄨㄟ"), ("wan", "ㄨㄢ"), ("wen", "ㄨㄣ"),
        ("wang", "ㄨㄤ"), ("weng", "ㄨㄥ"),
    ];
    let first = INITIALS.iter().find_map(|(latin, letter)| Some((*letter, pinyin.strip_prefix(latin)?)));
    let (letters, rest) = match first {
        Some((letter @ 'ㄓ'..='ㄙ', "i")) => return Some(letter.to_string()),
        Some((letter @ 'ㄐ'..='ㄒ', rest)) => (letter.to_string(), rest.replace('u', "v").replace("iv", "iu")),
        Some((letter, rest)) => (letter.to_string(), rest.to_string()),
        None => (String::new(), pinyin.to_string()),
    };
    let (_, end) = FINALS.iter().find(|(latin, _)| *latin == rest)?;
    Some(letters + end)
}

/// Text in which some characters are in pinyin or only its first letters, such as `ce`, `celue`, `cl` and `策lue`.
pub(super) struct Pinyin(Vec<char>);

impl Pinyin {
    pub(super) fn new(term: &str) -> Option<Self> {
        let typed: Vec<char> = term.chars().map(fold).collect();
        typed.iter().any(char::is_ascii_alphabetic).then_some(Self(typed))
    }

    /// The first match that starts before `end`.
    pub(super) fn find(&self, text: &str, end: usize) -> Option<Range<usize>> {
        if text.is_ascii() {
            return None;
        }
        let typed = self.0.as_slice();
        // Fast reject: `text` must contain at least one Han character, and any required literal
        // ASCII punctuation/digit (other than syllable apostrophe) must appear either as ASCII
        // or its full-width folded equivalent (e.g. `１` -> `1`, `－` -> `-`).
        if !text.contains(is_han) {
            return None;
        }
        for &c in typed {
            if c.is_ascii()
                && !c.is_ascii_alphabetic()
                && c != '\''
                && !text.as_bytes().contains(&(c as u8))
                && !text.contains(|ch| fold(ch) == c)
            {
                return None;
            }
        }
        let mut found = None;
        // The start of each match so far and how much of `typed` it has. Only the first one with the same rest counts.
        // There are ten ways to match 啊, so to follow every way through 啊啊啊啊啊啊 takes a million steps.
        let mut open: Vec<(usize, usize)> = Vec::new();
        let mut next = Vec::new();
        let mut reached = vec![usize::MAX; typed.len()];
        for (at, ch) in text.char_indices() {
            if found.is_none() && at < end {
                open.push((at, 0));
            } else if open.is_empty() {
                break;
            }
            for (start, from) in open.drain(..) {
                let mut complete = false;
                for_each_way(ch, typed, from, |to| {
                    if to == typed.len() {
                        complete = true;
                    } else if std::mem::replace(&mut reached[to], at) != at {
                        next.push((start, to));
                    }
                });
                if complete {
                    found = Some(start..at + ch.len_utf8());
                    break;
                }
            }
            std::mem::swap(&mut open, &mut next);
        }
        found
    }
}

fn fold(ch: char) -> char {
    half_width(ch).to_simple_or_ascii_fold_case()
}

/// Calls `follow` with the end of each part of `typed` that begins at `from` and stands for the character.
fn for_each_way(ch: char, typed: &[char], from: usize, mut follow: impl FnMut(usize)) {
    let left = &typed[from..];
    if left[0] == fold(ch) {
        return follow(from + 1);
    }
    for_each_reading(ch, |syllable| {
        let mut letters = syllable.chars();
        if letters.next() != Some(left[0]) {
            return;
        }
        follow(from + 1);
        // The first letters of 中国 are zg or zhg.
        if letters.next() == Some('h') && left.get(1) == Some(&'h') {
            follow(from + 2);
        }
        if let Some(len) = syllable_len(syllable, left, from == 1 && typed[0].is_ascii_alphabetic()) {
            follow(from + len);
            // Pinyin has ' before a, e and o.
            if left.get(len) == Some(&'\'') && left.get(len + 1).is_none_or(|next| "aeo".contains(*next)) {
                follow(from + len + 1);
            }
        }
    });
}

fn for_each_reading(ch: char, mut each: impl FnMut(&str)) {
    // The simplified form of 調 has a reading that the traditional one lacks.
    for ch in std::iter::once(ch).chain(Some(simplified(ch)).filter(|simple| *simple != ch)) {
        PINYIN.get_pinyins_and_for_each(ch, |pinyin| each(pinyin.notation(PinyinNotation::Ascii).unwrap_or_default()));
    }
}

/// How much of `typed` is the syllable. The last one can be incomplete.
fn syllable_len(syllable: &str, typed: &[char], after_first_letter: bool) -> Option<usize> {
    let same = |(letter, typed): (char, &char)| match (letter, typed) {
        ('v', 'ü') => true,
        // Many people type lue for lüe. But `clue` does not mean 策略.
        ('v', 'u') => syllable.ends_with('e') && !after_first_letter,
        _ => letter == *typed,
    };
    syllable.chars().zip(typed).all(same).then_some(syllable.len().min(typed.len()))
}

/// Until someone confirms it, a pinyin input method shows `xi'an` as `xi ' an` and `json` as `j son`.
/// Japanese ones can show `ice cream`, which stays two words.
// shortcut: `long run` looks like pinyin, so its rows show up only after someone confirms it.
pub fn join_pinyin(composing: &str) -> String {
    // A Mac uses the narrow space.
    let separators = [' ', '\'', '\u{2006}'];
    let parts = || composing.split(separators).map(|part| part.trim_start_matches(is_han)).filter(|part| !part.is_empty());
    // Input methods also take a syllable that is incomplete or has a typing error, such as `ton` and `tain`.
    let looks_like_pinyin = |part: &str| match part.as_bytes() {
        // A capital is always on its own, unlike in `Hong Kong`.
        b"er" | [b'A'..=b'Z'] => true,
        [b'i' | b'u' | b'v', _, ..] => false,
        [b'z' | b'c' | b's', b'h', rest @ ..] | [b'a'..=b'z', rest @ ..] => rest.iter().all(|ch| b"aeiouvng".contains(ch)),
        _ => false,
    };
    let is_pinyin = |part: &str| part.len() == 1 || ["zh", "ch", "sh"].contains(&part) || zhuyin(part).is_some();
    if parts().all(looks_like_pinyin) && parts().any(is_pinyin) {
        composing.replace(separators, "")
    } else {
        composing.to_string()
    }
}

/// A Zhuyin input method shows 近 for ㄐㄧㄣˋ and corrects it when more of 進展 follows. `searched` is what it showed
/// at the last search. After Backspace it stands for more than `composing`.
pub fn is_first_guess(composing: &str, searched: &str) -> bool {
    composing.ends_with(is_han) && Zhuyin::new(searched).is_some_and(|typed| typed.find(composing).is_some())
}

/// Common readings that only Taiwan uses, such as in 拖曳, 擷取, 暫停 and 什麼.
const TAIWAN: &str = "和ㄏㄢ 什ㄕㄜ 怎ㄗㄜ 麼ㄇㄛ 暫ㄓㄢ 液ㄧ 械ㄐㄧㄝ 波ㄆㄛ 攜ㄒㄧ 遍ㄆㄧㄢ 姊ㄐㄧㄝ 著ㄓㄠ 垃ㄌㄜ 圾ㄙㄜ 驟ㄗㄡ 擷ㄐㄧㄝ 曳ㄧ 酵ㄒㄧㄠ 癌ㄧㄢ \
    賜ㄙ 蝸ㄍㄨㄚ 淆ㄧㄠ 崖ㄧㄞ 摘ㄓㄜ";

/// Every reading of each character, such as `ㄉㄧㄠ ㄊㄧㄠ` for 調.
static SOUNDS: LazyLock<Vec<String>> = LazyLock::new(|| {
    let sounds = |ch| {
        let in_taiwan = TAIWAN.split_whitespace().filter_map(|entry| entry.strip_prefix(ch)).map(str::to_string);
        let mut sounds: Vec<String> = in_taiwan.collect();
        for_each_reading(ch, |reading| sounds.extend(zhuyin(reading)));
        sounds.sort();
        sounds.dedup();
        sounds.join(" ")
    };
    (FIRST_HAN..=LAST_HAN).filter_map(char::from_u32).map(sounds).collect()
});

/// Text in which some characters are still in Zhuyin, such as `中ㄨㄣ`.
#[derive(Clone)]
pub(super) struct Zhuyin(String);

fn plain(ch: char) -> char {
    simplified(ch).to_ascii_lowercase()
}

impl Zhuyin {
    pub(super) fn new(text: &str) -> Option<Self> {
        text.contains(is_zhuyin).then(|| Self(text.chars().map(plain).collect()))
    }

    /// The same without an input method, such as `su3cl3` for `ㄋㄧˇㄏㄠˇ`.
    /// Less than that is too short to tell it from mp4, 104 or the start of `vm ubuntu`.
    pub(super) fn from_keys(query: &str) -> Option<Self> {
        let enough = query.trim().len() > 4 || query.len() == 4 && query.ends_with(['3', '4', '6', '7']);
        if !enough || query.len() > super::LONGEST_TYPED {
            return None;
        }
        let letter = |typed: char| KEYS.chars().zip(LETTERS.chars()).find_map(|(key, letter)| (key == typed).then_some(letter));
        let typed: String = query.trim_start().chars().map(|ch| letter(ch.to_ascii_lowercase())).collect::<Option<_>>()?;
        // A syllable has up to one initial, one medial and one final, in this order.
        let order = |ch| match ch {
            'ㄅ'..='ㄙ' => 0,
            'ㄧ'..='ㄩ' => 1,
            _ => 2,
        };
        let mut syllables = typed.split(TONES).filter(|syllable| !syllable.is_empty());
        let valid = syllables.clone().all(|syllable| syllable.chars().map(order).is_sorted_by(|a, b| a < b));
        (valid && syllables.nth(1).is_some()).then_some(Self(typed))
    }

    pub(super) fn find(&self, text: &str) -> Option<Range<usize>> {
        text.char_indices().find_map(|(start, _)| {
            let after = after_zhuyin(&text[start..], &self.0)?;
            Some(start..text.len() - after.len())
        })
    }
}

fn sounds(ch: char) -> impl Iterator<Item = &'static str> {
    let sounds = if is_han(ch) { SOUNDS[(ch as u32 - FIRST_HAN) as usize].as_str() } else { "" };
    sounds.split(' ').filter(|sound| !sound.is_empty())
}

/// The text after the characters that `typed` stands for, if `text` starts with them.
fn after_zhuyin<'t>(text: &'t str, typed: &str) -> Option<&'t str> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    let after = chars.as_str();
    let follow = |left: &str| if left.is_empty() { Some(after) } else { after_zhuyin(after, left) };
    let first = typed.chars().next()?;
    if !is_zhuyin(first) {
        // Input methods convert each syllable at once, and correct it later. 進展 is 近ㄓ on the way.
        let same = first == plain(ch) || sounds(first).any(|sound| sounds(ch).any(|other| sound == other));
        return if same { follow(&typed[first.len_utf8()..]) } else { None };
    }
    sounds(ch).find_map(|sound| {
        // The last syllable may be incomplete.
        if sound.starts_with(typed) {
            return Some(after);
        }
        let left = typed.strip_prefix(sound)?;
        follow(left.strip_prefix(TONES).unwrap_or(left))
    })
}
