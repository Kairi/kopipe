//! Finds Korean text from what someone has typed for it so far. That can be Hangul with an
//! incomplete last syllable, only first consonants, the keys without an input method, or Latin letters.
use super::half_width;
use std::ops::Range;

// Keys on the usual (two-set) Korean keyboard. Capitals need Shift.
const INITIAL_KEYS: [&str; 19] = [
    "r", "R", "s", "e", "E", "f", "a", "q", "Q", "t", "T", "d", "w", "W", "c", "z", "x", "v", "g",
];
const VOWEL_KEYS: [&str; 21] = [
    "k", "o", "i", "O", "j", "p", "u", "P", "h", "hk", "ho", "hl", "y", "n", "nj", "np", "nl", "b", "m", "ml", "l",
];
const FINAL_KEYS: [&str; 28] = [
    "", "r", "R", "rt", "s", "sw", "sg", "e", "f", "fr", "fa", "fq", "ft", "fx", "fv", "fg", "a", "q", "qt", "t",
    "T", "d", "w", "c", "z", "x", "v", "g",
];
/// ㄱ to ㅎ on their own.
const CONSONANT_KEYS: [&str; 30] = [
    "r", "R", "rt", "s", "sw", "sg", "e", "E", "f", "fr", "fa", "fq", "ft", "fx", "fv", "fg", "a", "q", "Q", "qt",
    "t", "T", "d", "w", "W", "c", "z", "x", "v", "g",
];

// Latin letters. The first spelling is the official one (Revised Romanization), the others are common too.
const INITIALS: [&[&str]; 19] = [
    &["g", "k"], &["kk"], &["n"], &["d", "t"], &["tt"], &["r", "l"], &["m"], &["b", "p"], &["pp"], &["s", "sh"],
    &["ss"], &[""], &["j", "ch"], &["jj"], &["ch"], &["k"], &["t"], &["p"], &["h"],
];
const VOWELS: [&[&str]; 21] = [
    &["a"], &["ae"], &["ya"], &["yae"], &["eo", "u"], &["e"], &["yeo", "yu"], &["ye"], &["o"], &["wa"], &["wae"],
    &["oe"], &["yo"], &["u", "oo"], &["wo"], &["we"], &["wi"], &["yu"], &["eu", "u"], &["ui"], &["i"],
];
/// Here the second spelling is the official one before a vowel. It can be the same as the first.
const FINALS: [&[&str]; 28] = [
    &[""], &["k", "g"], &["k", "kk"], &["k", "ks", "gs"], &["n"], &["n", "nj"], &["n", "n", "nh"], &["t", "d", "j"],
    &["l", "r"], &["k", "lg", "l"], &["m", "lm"], &["l", "lb", "p"], &["l", "ls"], &["l", "lt"], &["p", "lp"],
    &["l", "r", "lh"], &["m"], &["p", "b"], &["p", "ps", "bs"], &["t", "s"], &["t", "ss", "s"], &["ng"], &["t", "j"],
    &["t", "ch"], &["k"], &["t", "t", "ch"], &["p"], &["t", "", "h"],
];

/// The letters for a final and the next initial that change each other, such as 합니다, hamnida.
/// With `all`, only those that no other spelling of the two covers. A second way to read the same letters would
/// double the time with every syllable.
fn joined(last: usize, next: usize, all: bool) -> Option<&'static str> {
    const G: usize = 0;
    const N: usize = 2;
    const D: usize = 3;
    const R: usize = 5;
    const M: usize = 6;
    const J: usize = 12;
    const H: usize = 18;
    let covered = match (last, next) {
        // Finals with ㅎ, as in 좋고, joko
        (27, G) => "k",
        (27, D) => "t",
        (27, J) => "ch",
        (6, G) => "nk",
        (6, D) => "nt",
        (6, J) => "nch",
        (15, G) => "lk",
        (15, D) => "lt",
        (15, J) => "lch",
        // 읽기, ilgi
        (9, G) => "lg",
        // 클립, keullip
        (_, R) if FINALS[last][0] == "l" => "ll",
        _ => "",
    };
    if !covered.is_empty() {
        return (!all).then_some(covered);
    }
    Some(match (FINALS[last][0], next) {
        ("k", N | R) | ("ng", R) => "ngn",
        ("k", M) => "ngm",
        ("t", N | R) => "nn",
        ("t", M) => "nm",
        ("p", N | R) | ("m", R) => "mn",
        ("p", M) => "mm",
        ("n", R) | ("l", N) => "ll",
        (sound @ ("k" | "t" | "p"), H) => sound,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum Unit {
    /// Positions of the initial, the vowel and the final in the tables.
    Syllable(usize, usize, usize),
    /// The keys of a letter on its own, as in ㅋㅋ or before its syllable is complete.
    Letter(&'static str),
    Other(char),
}

fn split_first(text: &str) -> Option<(Unit, &str)> {
    // A Mac writes the parts of a syllable in a file name as separate characters.
    fn part(text: &str, first: char, count: usize) -> Option<(usize, &str)> {
        let mut chars = text.chars();
        let at = (chars.next()? as usize).checked_sub(first as usize)?;
        (at < count).then_some((at, chars.as_str()))
    }
    let mut chars = text.chars();
    let ch = chars.next()?;
    let rest = chars.as_str();
    let after = |first: char| ch as usize - first as usize;
    Some(match ch {
        '가'..='힣' => {
            let at = after('가');
            (Unit::Syllable(at / 588, at % 588 / 28, at % 28), rest)
        }
        'ㄱ'..='ㅎ' => (Unit::Letter(CONSONANT_KEYS[after('ㄱ')]), rest),
        'ㅏ'..='ㅣ' => (Unit::Letter(VOWEL_KEYS[after('ㅏ')]), rest),
        '\u{1100}'..='\u{1112}' => match part(rest, '\u{1161}', 21) {
            Some((vowel, rest)) => {
                let (last, rest) = part(rest, '\u{11A8}', 27).map_or((0, rest), |(at, rest)| (at + 1, rest));
                (Unit::Syllable(after('\u{1100}'), vowel, last), rest)
            }
            None => (Unit::Letter(INITIAL_KEYS[after('\u{1100}')]), rest),
        },
        _ => (Unit::Other(ch), rest),
    })
}

fn units(mut text: &str) -> impl Iterator<Item = Unit> {
    std::iter::from_fn(move || {
        let (unit, rest) = split_first(text)?;
        text = rest;
        Some(unit)
    })
}

fn contains_hangul(text: &str) -> bool {
    !text.is_ascii() && text.contains(|ch| matches!(ch, '가'..='힣' | 'ㄱ'..='ㅣ' | '\u{1100}'..='\u{1112}'))
}

fn plain(ch: char) -> char {
    half_width(ch).to_lowercase().next().unwrap_or(ch)
}

fn keys(text: &str) -> String {
    let mut keys = String::with_capacity(text.len());
    for unit in units(text) {
        match unit {
            Unit::Syllable(initial, vowel, last) => {
                keys.extend([INITIAL_KEYS[initial], VOWEL_KEYS[vowel], FINAL_KEYS[last]]);
            }
            Unit::Letter(letter) => keys.push_str(letter),
            Unit::Other(ch) => keys.push(plain(ch)),
        }
    }
    keys
}

/// Latin text that someone may mean with Hangul, such as `hello` for `ㅗ디ㅣㅐ` and `seoul` for `서울`.
pub(super) fn latin(term: &str) -> Vec<String> {
    if !contains_hangul(term) {
        return Vec::new();
    }
    let keys = keys(term).to_lowercase();
    let mut spelled = String::new();
    let mut last = 0;
    for unit in units(term) {
        match unit {
            Unit::Syllable(initial, vowel, next_last) => {
                if let Some(both) = joined(last, initial, false) {
                    spelled.push_str(both);
                } else {
                    let before_vowel = usize::from(INITIALS[initial] == [""]).min(FINALS[last].len() - 1);
                    spelled.extend([FINALS[last][before_vowel], INITIALS[initial][0]]);
                }
                spelled.push_str(VOWELS[vowel][0]);
                last = next_last;
            }
            Unit::Other(ch) => {
                spelled.push_str(FINALS[std::mem::take(&mut last)][0]);
                spelled.push(plain(ch));
            }
            // A letter without its syllable has no sound.
            Unit::Letter(_) => return vec![keys],
        }
    }
    spelled.push_str(FINALS[last][0]);
    vec![keys, spelled]
}

pub(super) struct Typed {
    /// Keys for Hangul, otherwise the letters as typed.
    typed: String,
    pub(super) in_hangul: bool,
    first_consonants: bool,
}

impl Typed {
    pub(super) fn new(term: &str) -> Option<Self> {
        let in_hangul = contains_hangul(term);
        // A longer word in Latin letters is a token. Every letter takes stack, and time with each syllable of the text.
        (in_hangul || term.is_ascii() && term.len() <= 64).then(|| Self {
            typed: if in_hangul { keys(term).replace(' ', "") } else { term.to_ascii_lowercase() },
            in_hangul,
            first_consonants: term.chars().all(|ch| matches!(ch, 'ㄱ'..='ㅎ')),
        })
    }

    pub(super) fn find(&self, text: &str) -> Option<Range<usize>> {
        if !contains_hangul(text) {
            return None;
        }
        let mut rest = text;
        while let Some((_, after)) = split_first(rest) {
            if let Some(left) = self.after_match(rest) {
                let range = text.len() - rest.len()..text.len() - left.len();
                if contains_hangul(&text[range.clone()]) {
                    return Some(range);
                }
            }
            rest = after;
        }
        None
    }

    /// The text after the match if `text` starts with one.
    fn after_match<'t>(&self, text: &'t str) -> Option<&'t str> {
        if self.in_hangul {
            return self.after_keys(text, false).or_else(|| {
                if self.first_consonants { self.after_keys(text, true) } else { None }
            });
        }
        // Short words are mostly English, such as run, tls, push and port. So these need the official spelling.
        let keys = if self.typed.len() > 3 { self.after_keys(text, false) } else { None };
        keys.or_else(|| after_spelling(text, Part::Initial, &self.typed, self.typed.len() > 4))
    }

    fn after_keys<'t>(&self, text: &'t str, first_consonants: bool) -> Option<&'t str> {
        let mut left = self.typed.as_str();
        let mut rest = text;
        while let Some((unit, after)) = split_first(rest) {
            let mut other = [0; 4];
            let keys = match unit {
                Unit::Syllable(initial, ..) if first_consonants => [INITIAL_KEYS[initial], "", ""],
                Unit::Syllable(initial, vowel, last) => [INITIAL_KEYS[initial], VOWEL_KEYS[vowel], FINAL_KEYS[last]],
                Unit::Letter(letter) => [letter, "", ""],
                // Korean writers differ in where they put spaces.
                Unit::Other(' ') if self.in_hangul && rest.len() < text.len() => [""; 3],
                Unit::Other(ch) => [&*plain(ch).encode_utf8(&mut other), "", ""],
            };
            for key in keys {
                let (typed, next) = left.split_at_checked(key.len().min(left.len()))?;
                let key = &key.as_bytes()[..typed.len()];
                if key != typed.as_bytes() && (self.in_hangul || !key.eq_ignore_ascii_case(typed.as_bytes())) {
                    return None;
                }
                left = next;
                if left.is_empty() {
                    return Some(after);
                }
            }
            rest = after;
        }
        None
    }
}

#[derive(Clone, Copy)]
enum Part {
    Initial,
    Vowel,
    Final,
}

/// The text after the syllables that `typed` spells in Latin letters, from `part` of the first one.
/// Without `all`, only the official spelling counts.
fn after_spelling<'t>(mut text: &'t str, part: Part, mut typed: &str, all: bool) -> Option<&'t str> {
    let (initial, vowel, last, after) = loop {
        match split_first(text)? {
            (Unit::Syllable(initial, vowel, last), after) => break (initial, vowel, last, after),
            (Unit::Letter(_), _) => return None,
            (Unit::Other(ch), after) => {
                typed = typed.strip_prefix(plain(ch))?;
                if typed.is_empty() {
                    return Some(after);
                }
                text = after;
            }
        }
    };
    // What is typed so far may end inside a spelling.
    let follow = |spelling: &str, text: &'t str, part: Part| match typed.strip_prefix(spelling) {
        Some("") => Some(after),
        Some(left) => after_spelling(text, part, left, all),
        None => spelling.starts_with(typed).then_some(after),
    };
    let count = if all { usize::MAX } else { 1 };
    match part {
        Part::Initial => INITIALS[initial].iter().take(count).find_map(|spelling| follow(spelling, text, Part::Vowel)),
        Part::Vowel => VOWELS[vowel].iter().take(count).find_map(|spelling| follow(spelling, text, Part::Final)),
        Part::Final => {
            let next = match split_first(after) {
                Some((Unit::Syllable(next, ..), end)) => Some((next, end)),
                _ => None,
            };
            // Before a vowel a final can sound different, such as the r in 파일을, paireul.
            let count = if next.is_some_and(|(next, _)| INITIALS[next] == [""]) { usize::MAX } else { count };
            let both = next.and_then(|(next, end)| {
                let both = joined(last, next, all)?;
                if typed == both { Some(end) } else { follow(both, after, Part::Vowel) }
            });
            both.or_else(|| {
                let twice = usize::from(FINALS[last].get(1) == FINALS[last].first());
                FINALS[last].iter().skip(twice).take(count).find_map(|spelling| follow(spelling, after, Part::Initial))
            })
        }
    }
}
