use crate::model::{Snippet, SnippetFolder};
use crate::search::KopipeMatcher;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaceholderKind {
    /// `{{name}}` or `{{name:default}}`
    Text { default_value: String },
    /// `{{env|dev|stg|prod}}`
    Choice { options: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomPlaceholder {
    pub name: String,
    pub kind: PlaceholderKind,
}

#[derive(Debug, Clone, Default)]
pub struct BuiltinContext {
    pub clipboard: String,
    pub hostname: String,
    pub now_epoch_secs: Option<i64>,
}

/// Extracts unique custom placeholders (excluding built-ins like `date`, `time`, `datetime`,
/// `clipboard`, `hostname`) in first-appearance order.
pub fn extract_custom_placeholders(template: &str) -> Vec<CustomPlaceholder> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in iter_tokens(template) {
        if is_builtin_token(raw) {
            continue;
        }
        let parsed = parse_custom_token(raw);
        if seen.insert(parsed.name.clone()) {
            out.push(parsed);
        }
    }
    out
}

/// Expands both built-in variables (`{{date}}`, `{{date:%Y/%m/%d}}`, `{{time}}`, `{{datetime}}`,
/// `{{clipboard}}`, `{{hostname}}`, `{{uuid}}`) and user-supplied custom placeholder values.
pub fn expand_template(
    template: &str,
    values: &BTreeMap<String, String>,
    ctx: &BuiltinContext,
) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;

    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let raw_token = after_open[..end].trim();
        let replacement = resolve_token(raw_token, values, ctx);
        out.push_str(&replacement);
        rest = &after_open[end + 2..];
    }
    out.push_str(rest);
    out
}

fn iter_tokens(template: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            break;
        };
        let token = after_open[..end].trim();
        if !token.is_empty() {
            tokens.push(token);
        }
        rest = &after_open[end + 2..];
    }
    tokens
}

fn is_builtin_token(token: &str) -> bool {
    matches!(token, "date" | "time" | "datetime" | "clipboard" | "hostname" | "uuid")
        || token.starts_with("date:")
}

fn parse_custom_token(token: &str) -> CustomPlaceholder {
    if let Some((name, rest)) = token.split_once('|') {
        let options: Vec<String> = rest
            .split('|')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !options.is_empty() {
            return CustomPlaceholder {
                name: name.trim().to_string(),
                kind: PlaceholderKind::Choice { options },
            };
        }
    }
    if let Some((name, default_val)) = token.split_once(':') {
        return CustomPlaceholder {
            name: name.trim().to_string(),
            kind: PlaceholderKind::Text {
                default_value: default_val.trim().to_string(),
            },
        };
    }
    CustomPlaceholder {
        name: token.to_string(),
        kind: PlaceholderKind::Text {
            default_value: String::new(),
        },
    }
}

fn uuid_v4() -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&ulid::Ulid::new().to_bytes());
    hasher.update(&ulid::Ulid::new().to_bytes());
    let mut bytes = *hasher.finalize().as_bytes();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = blake3::Hash::from_bytes(bytes).to_hex();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

fn add_calendar_days(year: i64, month: u32, day: u32, offset_days: i64) -> (i64, u32, u32, &'static str) {
    let days = days_from_civil(year, month.into(), day.into()) + offset_days;
    let (y, m, d, ..) = civil_from_unix_utc(days * 86_400);
    let weekday = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"]
        [days.rem_euclid(7) as usize];
    (y, m, d, weekday)
}

/// Formats a Unix timestamp in milliseconds as `YYYY-MM-DD HH:MM:SS` in local time.
pub fn format_local_datetime(epoch_ms: i64) -> String {
    let (y, m, d, hh, mm, ss) = local_civil_for_unix_secs(epoch_ms.div_euclid(1_000));
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
}

fn relative_date(spec: &str) -> Option<(i64, &str)> {
    let (offset, format) = spec.split_once(':').unwrap_or((spec, "%Y-%m-%d"));
    if !offset.starts_with(['+', '-']) {
        return None;
    }
    let days = if let Some(days) = offset.strip_suffix('d') {
        i64::from(days.parse::<i32>().ok()?)
    } else {
        i64::from(offset.strip_suffix('w')?.parse::<i32>().ok()?) * 7
    };
    Some((days, format))
}

fn resolve_token(token: &str, values: &BTreeMap<String, String>, ctx: &BuiltinContext) -> String {
    if token == "uuid" {
        return uuid_v4();
    }
    if token == "clipboard" {
        return ctx.clipboard.clone();
    }
    if token == "hostname" {
        return ctx.hostname.clone();
    }

    if token == "date"
        || token.starts_with("date:")
        || token == "time"
        || token == "datetime"
    {
        let (y, m, d, hh, mm, ss) = match ctx.now_epoch_secs {
            Some(secs) => civil_from_unix_utc(secs),
            None => local_civil_now(),
        };
        if token == "date" {
            return format!("{y:04}-{m:02}-{d:02}");
        }
        if let Some(spec) = token.strip_prefix("date:") {
            let (offset, fmt) = relative_date(spec).unwrap_or((0, spec));
            let (y, m, d, weekday) = add_calendar_days(y, m, d, offset);
            return fmt
                .replace("%a", &weekday[..3])
                .replace("%A", weekday)
                .replace("%Y", &format!("{y:04}"))
                .replace("%m", &format!("{m:02}"))
                .replace("%d", &format!("{d:02}"))
                .replace("%H", &format!("{hh:02}"))
                .replace("%M", &format!("{mm:02}"))
                .replace("%S", &format!("{ss:02}"));
        }
        if token == "time" {
            return format!("{hh:02}:{mm:02}:{ss:02}");
        }
        return format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}");
    }

    let custom = parse_custom_token(token);
    if let Some(val) = values.get(&custom.name) {
        return val.clone();
    }
    match custom.kind {
        PlaceholderKind::Text { default_value } => default_value,
        PlaceholderKind::Choice { options } => options.into_iter().next().unwrap_or_default(),
    }
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy)]
struct SystemTimeWin {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(windows)]
unsafe extern "system" {
    fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
    fn SystemTimeToTzSpecificLocalTime(
        lp_time_zone_information: *const std::ffi::c_void,
        lp_universal_time: *const SystemTimeWin,
        lp_local_time: *mut SystemTimeWin,
    ) -> i32;
    fn TzSpecificLocalTimeToSystemTime(
        lp_time_zone_information: *const std::ffi::c_void,
        lp_local_time: *const SystemTimeWin,
        lp_universal_time: *mut SystemTimeWin,
    ) -> i32;
}

fn local_civil_for_unix_secs(epoch_secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    #[cfg(unix)]
    {
        let t = epoch_secs as libc::time_t;
        if t as i64 == epoch_secs {
            let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
            let ptr = unsafe { libc::localtime_r(&t, tm.as_mut_ptr()) };
            if !ptr.is_null() {
                let tm = unsafe { tm.assume_init() };
                return (
                    (tm.tm_year as i64) + 1900,
                    (tm.tm_mon + 1) as u32,
                    tm.tm_mday as u32,
                    tm.tm_hour as u32,
                    tm.tm_min as u32,
                    tm.tm_sec.clamp(0, 59) as u32,
                );
            }
        }
    }
    #[cfg(windows)]
    {
        let (y, m, d, hh, mm, ss) = civil_from_unix_utc(epoch_secs);
        if let Ok(year) = u16::try_from(y)
            && year >= 1601
        {
            let utc = SystemTimeWin {
                year,
                month: m as u16,
                day_of_week: 0,
                day: d as u16,
                hour: hh as u16,
                minute: mm as u16,
                second: ss as u16,
                milliseconds: 0,
            };
            let mut local = std::mem::MaybeUninit::<SystemTimeWin>::zeroed();
            let ok = unsafe {
                SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, local.as_mut_ptr())
            };
            if ok != 0 {
                let st = unsafe { local.assume_init() };
                return (
                    st.year as i64,
                    st.month as u32,
                    st.day as u32,
                    st.hour as u32,
                    st.minute as u32,
                    st.second as u32,
                );
            }
        }
    }
    civil_from_unix_utc(epoch_secs)
}

fn local_civil_now() -> (i64, u32, u32, u32, u32, u32) {
    #[cfg(windows)]
    {
        let mut st = std::mem::MaybeUninit::<SystemTimeWin>::zeroed();
        unsafe { GetLocalTime(st.as_mut_ptr()) };
        let st = unsafe { st.assume_init() };
        if st.year >= 1970 {
            return (
                st.year as i64,
                st.month as u32,
                st.day as u32,
                st.hour as u32,
                st.minute as u32,
                st.second as u32,
            );
        }
    }
    let epoch_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    local_civil_for_unix_secs(epoch_secs)
}

/// Milliseconds that local time is ahead of UTC at the given Unix timestamp (DST-aware).
pub fn local_utc_offset_ms_for_timestamp(epoch_ms: i64) -> i64 {
    let epoch_secs = epoch_ms.div_euclid(1_000);
    let (y, m, d, hh, mm, ss) = local_civil_for_unix_secs(epoch_secs);
    let local_secs = days_from_civil(y, m.into(), d.into()) * 86_400
        + i64::from(hh * 3600 + mm * 60 + ss);
    (local_secs - epoch_secs) * 1_000
}

/// Milliseconds that local time is currently ahead of UTC.
pub fn local_utc_offset_ms() -> i64 {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    local_utc_offset_ms_for_timestamp(now_ms)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(year) { 29 } else { 28 },
        _ => 0,
    }
}

fn local_midnight_epoch_ms(year: i64, month: u32, day: u32) -> Option<i64> {
    #[cfg(unix)]
    {
        if let (Ok(tm_year), Ok(tm_mon), Ok(tm_mday)) = (
            libc::c_int::try_from(year - 1900),
            libc::c_int::try_from(month as i64 - 1),
            libc::c_int::try_from(day as i64),
        ) {
            let mut tm: libc::tm = unsafe { std::mem::zeroed() };
            tm.tm_year = tm_year;
            tm.tm_mon = tm_mon;
            tm.tm_mday = tm_mday;
            tm.tm_hour = 0;
            tm.tm_min = 0;
            tm.tm_sec = 0;
            tm.tm_isdst = -1;
            let secs = unsafe { libc::mktime(&mut tm) };
            if secs != -1 || (year == 1970 && month == 1 && day == 1) {
                return Some((secs as i64).saturating_mul(1_000));
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(win_year) = u16::try_from(year)
            && win_year >= 1601
        {
            let local = SystemTimeWin {
                year: win_year,
                month: month as u16,
                day_of_week: 0,
                day: day as u16,
                hour: 0,
                minute: 0,
                second: 0,
                milliseconds: 0,
            };
            let mut utc = std::mem::MaybeUninit::<SystemTimeWin>::zeroed();
            let ok = unsafe {
                TzSpecificLocalTimeToSystemTime(std::ptr::null(), &local, utc.as_mut_ptr())
            };
            if ok != 0 {
                let st = unsafe { utc.assume_init() };
                let utc_secs = days_from_civil(st.year as i64, st.month as i64, st.day as i64)
                    * 86_400
                    + i64::from(st.hour as u32 * 3600 + st.minute as u32 * 60 + st.second as u32);
                return Some(utc_secs.saturating_mul(1_000));
            }
        }
    }
    let approx_utc_ms = days_from_civil(year, month.into(), day.into()) * 86_400_000;
    let offset = local_utc_offset_ms_for_timestamp(approx_utc_ms);
    Some(approx_utc_ms - offset)
}

/// Start (`00:00:00.000`) and end (`23:59:59.999`) epoch milliseconds of a local calendar day,
/// respecting DST transitions (including 23-hour and 25-hour days).
pub fn local_day_bounds_ms(year: i64, month: u32, day: u32) -> Option<(i64, i64)> {
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
    {
        return None;
    }
    let start_ms = local_midnight_epoch_ms(year, month, day)?;
    let next_days = days_from_civil(year, month.into(), day.into()) + 1;
    let (ny, nm, nd, _, _, _) = civil_from_unix_utc(next_days * 86_400);
    let end_ms = local_midnight_epoch_ms(ny, nm, nd)
        .map(|next_start| next_start.saturating_sub(1))
        .unwrap_or_else(|| start_ms.saturating_add(86_400_000 - 1));
    Some((start_ms, end_ms))
}

/// Start of the local calendar day that contains `epoch_ms`.
pub(crate) fn local_day_start_ms(epoch_ms: i64) -> Option<i64> {
    let local_ms = epoch_ms + local_utc_offset_ms_for_timestamp(epoch_ms);
    let (y, m, d, _, _, _) = civil_from_unix_utc(local_ms.div_euclid(1_000));
    local_day_bounds_ms(y, m, d).map(|(start, _)| start)
}

/// Howard Hinnant's days-from-civil algorithm (days since 1970-01-01).
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant's civil-from-days algorithm (UTC).
fn civil_from_unix_utc(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400) as u32;
    let hh = secs_of_day / 3600;
    let mm = (secs_of_day % 3600) / 60;
    let ss = secs_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    if m <= 2 {
        y += 1;
    }
    (y, m, d, hh, mm, ss)
}

pub fn snippet_keyword(raw: &str) -> Option<&str> {
    let keyword = raw.trim().trim_start_matches(';').trim_start();
    (!keyword.is_empty()).then_some(keyword)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum SnippetMatch {
    ExactKeyword,
    KeywordPrefix,
    Other,
}

pub fn snippet_match_rank(matcher: &KopipeMatcher<'_>, snippet: &Snippet, folder_name: Option<&str>) -> Option<SnippetMatch> {
    if matcher.is_empty() {
        return Some(SnippetMatch::Other);
    }
    let query = matcher.query.trim();
    let prefix = query.strip_prefix(';');
    let keyword = snippet.shortcut_keyword.as_deref().and_then(snippet_keyword);
    if let Some(keyword) = keyword {
        let key = keyword.to_lowercase();
        let needle = prefix.unwrap_or(query).to_lowercase();
        if key == needle {
            return Some(SnippetMatch::ExactKeyword);
        }
        if key.starts_with(&needle) {
            return Some(SnippetMatch::KeywordPrefix);
        }
    }
    if prefix.is_some() {
        return None;
    }
    (matcher.matches_text(&snippet.title)
        || matcher.matches_text(&snippet.body)
        || keyword.is_some_and(|k| matcher.matches_text(k))
        || folder_name.is_some_and(|f| matcher.matches_text(f)))
        .then_some(SnippetMatch::Other)
}

pub fn matches_snippet(matcher: &KopipeMatcher<'_>, snippet: &Snippet, folder_name: Option<&str>) -> bool {
    snippet_match_rank(matcher, snippet, folder_name).is_some()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetImportItem {
    pub folder: String,
    pub title: String,
    pub body: String,
    pub shortcut_keyword: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetBundle {
    pub folders: Vec<SnippetFolder>,
    pub snippets: Vec<Snippet>,
}

/// Parses either a JSON array of `SnippetImportItem` or a Clipy-compatible XML snippet export.
pub fn parse_snippet_import(raw: &str) -> Result<Vec<SnippetImportItem>> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        if let Ok(items) = serde_json::from_str::<Vec<SnippetImportItem>>(trimmed) {
            return Ok(items);
        }
        #[derive(Deserialize)]
        struct Wrapped {
            snippets: Vec<SnippetImportItem>,
        }
        let wrapped: Wrapped = serde_json::from_str(trimmed)?;
        return Ok(wrapped.snippets);
    }
    if trimmed.starts_with('<') {
        return Ok(parse_clipy_xml(trimmed));
    }
    anyhow::bail!("unsupported snippet import format (expected JSON or Clipy XML)");
}

fn parse_clipy_xml(xml: &str) -> Vec<SnippetImportItem> {
    let mut results = Vec::new();
    let mut rest = xml;
    while let Some(folder_start) = rest.find("<folder>") {
        let after_folder = &rest[folder_start + "<folder>".len()..];
        let Some(folder_end) = after_folder.find("</folder>") else {
            break;
        };
        let folder_block = &after_folder[..folder_end];
        let folder_name = extract_xml_tag(folder_block, "title")
            .unwrap_or_else(|| "General".to_string());

        let mut snip_rest = folder_block;
        while let Some(s_start) = snip_rest.find("<snippet>") {
            let after_s = &snip_rest[s_start + "<snippet>".len()..];
            let Some(s_end) = after_s.find("</snippet>") else {
                break;
            };
            let s_block = &after_s[..s_end];
            if let (Some(title), Some(body)) = (
                extract_xml_tag(s_block, "title"),
                extract_xml_tag(s_block, "content"),
            ) {
                results.push(SnippetImportItem {
                    folder: folder_name.clone(),
                    title,
                    body,
                    shortcut_keyword: None,
                });
            }
            snip_rest = &after_s[s_end + "</snippet>".len()..];
        }

        rest = &after_folder[folder_end + "</folder>".len()..];
    }
    results
}

fn extract_xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    let raw = &block[start..end];
    Some(
        raw.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// Convert a captured AI prompt into a reusable `(title, template_body)` snippet,
/// automatically extracting URLs and file paths into `{{url}}` / `{{file}}` placeholders.
pub fn promote_prompt_to_snippet_template(prompt: &str) -> (String, String) {
    let trimmed = prompt.trim();
    let first_line = trimmed
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("Prompt Snippet");
    let mut title: String = first_line.chars().take(44).collect();
    if first_line.chars().count() > 44 {
        title.push_str("...");
    }

    let mut url_idx = 0usize;
    let mut file_idx = 0usize;
    let mut out_lines = Vec::new();
    for line in trimmed.lines() {
        let mut out_tokens = Vec::new();
        for tok in line.split(' ') {
            let leading: String = tok
                .chars()
                .take_while(|c| matches!(c, '(' | '[' | '"' | '\'' | '`'))
                .collect();
            let rest = &tok[leading.len()..];
            let trailing_len = rest
                .chars()
                .rev()
                .take_while(|c| matches!(c, ')' | ']' | '"' | '\'' | '`' | ',' | ';' | ':'))
                .map(char::len_utf8)
                .sum::<usize>();
            let core = &rest[..rest.len().saturating_sub(trailing_len)];
            let trailing = &rest[rest.len().saturating_sub(trailing_len)..];

            if core.starts_with("http://") || core.starts_with("https://") {
                url_idx += 1;
                let var = if url_idx == 1 {
                    "{{url}}".to_string()
                } else {
                    format!("{{{{url_{url_idx}}}}}")
                };
                out_tokens.push(format!("{leading}{var}{trailing}"));
            } else if looks_like_file_path(core) {
                file_idx += 1;
                let var = if file_idx == 1 {
                    "{{file}}".to_string()
                } else {
                    format!("{{{{file_{file_idx}}}}}")
                };
                out_tokens.push(format!("{leading}{var}{trailing}"));
            } else {
                out_tokens.push(tok.to_string());
            }
        }
        out_lines.push(out_tokens.join(" "));
    }

    (title, out_lines.join("\n"))
}

fn looks_like_file_path(token: &str) -> bool {
    if token.len() < 4 || token.contains("://") || token.starts_with("{{") {
        return false;
    }
    let has_ext = [
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".py", ".go", ".toml", ".json", ".yaml", ".yml",
        ".md", ".html", ".css", ".sql", ".sh", ".ps1",
    ]
    .iter()
    .any(|ext| token.ends_with(ext));
    has_ext || (token.contains('/') && token.chars().all(|c| !c.is_whitespace()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_expands_builtin_and_custom_placeholders() {
        let tpl = "Hi {{name:team}}, deploy to {{env|dev|stg|prod}} on {{date}} (clip={{clipboard}})";
        let custom = extract_custom_placeholders(tpl);
        assert_eq!(custom.len(), 2);
        assert_eq!(custom[0].name, "name");
        assert_eq!(
            custom[0].kind,
            PlaceholderKind::Text {
                default_value: "team".to_string()
            }
        );
        assert_eq!(
            custom[1],
            CustomPlaceholder {
                name: "env".to_string(),
                kind: PlaceholderKind::Choice {
                    options: vec!["dev".into(), "stg".into(), "prod".into()]
                }
            }
        );

        let mut values = BTreeMap::new();
        values.insert("name".to_string(), "Kairi".to_string());
        values.insert("env".to_string(), "prod".to_string());
        let ctx = BuiltinContext {
            clipboard: "v1.2.3".to_string(),
            hostname: "omarchy".to_string(),
            // 2026-12-18 06:00:00 UTC
            now_epoch_secs: Some(1_797_573_600),
        };
        let expanded = expand_template(tpl, &values, &ctx);
        assert_eq!(
            expanded,
            "Hi Kairi, deploy to prod on 2026-12-18 (clip=v1.2.3)"
        );
    }

    #[test]
    fn builtin_dates_shift_calendar_days_and_uuids_have_v4_layout() {
        let template = "{{date:+1d}} {{date:-7d}} {{date:+2w}} {{date:+1d:%Y/%m/%d}} {{date:%Y-%m-%d (%a)}} {{date:%A}}";
        assert!(extract_custom_placeholders(template).is_empty());
        let ctx = BuiltinContext {
            now_epoch_secs: Some(days_from_civil(2024, 2, 28) * 86_400 + 23 * 3600),
            ..Default::default()
        };
        let expand = |s| expand_template(s, &BTreeMap::new(), &ctx);
        assert_eq!(expand(template), "2024-02-29 2024-02-21 2024-03-13 2024/02/29 2024-02-28 (Wed) Wednesday");
        assert_eq!(expand("{{date:+11d:%a %H:%M}} {{date:-9w}}"), "Sun 23:00 2023-12-27");
        assert!(extract_custom_placeholders("{{uuid}} {{date:invalid}}").is_empty());
        let id = expand("{{uuid}}");
        assert_ne!(id, expand("{{uuid}}"));
        assert_eq!(id.split('-').map(str::len).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
        assert!(id.replace('-', "").bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(id.as_bytes()[14], b'4');
        assert!(matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }

    #[test]
    fn imports_clipy_xml_and_json_snippets() {
        let xml = r#"
        <folders>
          <folder>
            <title>Work</title>
            <snippets>
              <snippet>
                <title>Greeting</title>
                <content>Hello &amp; welcome, {{name}}!</content>
              </snippet>
            </snippets>
          </folder>
        </folders>
        "#;
        let parsed = parse_snippet_import(xml).expect("parse xml");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].folder, "Work");
        assert_eq!(parsed[0].title, "Greeting");
        assert_eq!(parsed[0].body, "Hello & welcome, {{name}}!");
    }

    #[test]
    fn local_day_bounds_validate_calendar_dates_and_align_with_timestamp_offset() {
        assert!(local_day_bounds_ms(2026, 2, 30).is_none());
        assert!(local_day_bounds_ms(2026, 13, 1).is_none());
        assert!(local_day_bounds_ms(2024, 2, 29).is_some());
        assert!(local_day_bounds_ms(2026, 2, 29).is_none());

        for (y, m, d) in [(2026, 1, 15), (2026, 3, 8), (2026, 7, 15), (2026, 11, 1)] {
            let (start, end) = local_day_bounds_ms(y, m, d).expect("valid day");
            let span_ms = end - start + 1;
            // Regular days are 24h; DST transition days are 23h or 25h.
            assert!(
                matches!(span_ms, 82_800_000 | 86_400_000 | 90_000_000),
                "unexpected day span {span_ms}ms for {y}-{m:02}-{d:02}"
            );
            let midday = start + 12 * 3_600_000;
            let offset = local_utc_offset_ms_for_timestamp(midday);
            let local_start = start + local_utc_offset_ms_for_timestamp(start);
            assert_eq!(local_start.rem_euclid(86_400_000), 0);
            assert!(offset.abs() <= 14 * 3_600_000);
        }
    }
}
