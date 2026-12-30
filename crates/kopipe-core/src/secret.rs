use serde::{Deserialize, Serialize};
use ulid::Ulid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretItem {
    pub id: Ulid,
    pub label: String,
    pub detector: String,
    pub masked_preview: String,
    pub secret_value: String,
    pub source_app: Option<String>,
    pub pinned: bool,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretSummary {
    pub id: Ulid,
    pub label: String,
    pub detector: String,
    pub masked_preview: String,
    pub source_app: Option<String>,
    pub pinned: bool,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
}

impl SecretSummary {
    pub fn matches(&self, query: &str) -> bool {
        let query = crate::search::TermQuery::new(query.trim(), false);
        [&self.label, &self.detector, self.source_app.as_ref().unwrap_or(&self.detector)]
            .iter()
            .any(|field| query.is_match(field))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretAuditRecord {
    pub id: Ulid,
    pub secret_id: Ulid,
    pub secret_label: String,
    pub requester: String,
    pub decision: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretMatch {
    pub detector: String,
    pub label: String,
}

/// Mask a secret value for safe display in UI and MCP list responses.
pub fn mask_secret(value: &str) -> String {
    let trimmed = value.trim();
    // A detected secret can be embedded in arbitrary text. Only a standalone
    // provider token is safe to identify by its prefix and last four bytes.
    let standalone = token(trimmed).is_some_and(|found| match found.detector.as_str() {
        "aws_access_key" => trimmed.len() == 20,
        "jwt" => {
            trimmed.split('.').count() == 3 && trimmed.bytes().all(|b| b == b'.' || token_byte(b))
        }
        _ => trimmed.bytes().all(token_byte),
    });
    if !standalone {
        return "••••••••".into();
    }
    let prefix_len = if trimmed.starts_with("kopipe-vk1:") || trimmed.starts_with("kopipe-sk1:") {
        11
    } else if trimmed.starts_with("sk-proj-") {
        8
    } else if trimmed.starts_with("sk-ant-") || trimmed.starts_with("github_pat_") {
        7
    } else if trimmed.starts_with("sk-")
        || trimmed.starts_with("ghp_")
        || trimmed.starts_with("gho_")
        || trimmed.starts_with("xox")
        || trimmed.starts_with("AIza")
        || trimmed.starts_with("AKIA")
    {
        4
    } else {
        3
    };
    let prefix = &trimmed[..prefix_len];
    let suffix = &trimmed[trimmed.len() - 4..];
    format!("{prefix}••••••{suffix}")
}

/// Detect whether copied text looks like an API key, token, JWT, private key, or matches custom patterns.
pub fn detect_secret(text: &str, custom_patterns: &[String]) -> Option<SecretMatch> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Check custom patterns against the entire text once.
    for pat in custom_patterns {
        let p = pat.trim();
        if !p.is_empty() && trimmed.contains(p) {
            return Some(secret("custom_pattern", "Custom Secret"));
        }
    }

    if let Some(found) = detect_kopipe_key(trimmed) {
        return Some(found);
    }

    if trimmed.contains("-----BEGIN ") && trimmed.contains("PRIVATE KEY-----") {
        return Some(secret("private_key", "Private Key (PEM)"));
    }

    // Only ASCII punctuation and token starts can introduce a built-in match.
    // These offsets are UTF-8 boundaries, even next to non-ASCII text.
    let bytes = trimmed.as_bytes();
    for (i, byte) in trimmed.bytes().enumerate() {
        if matches!(byte, b'=' | b':') {
            let rest = &trimmed[i + 1..];
            if byte == b':'
                && let Some(url) = rest.strip_prefix("//")
            {
                if has_url_password(url) {
                    return Some(secret("url_password", "URL Password"));
                }
            } else if let Some(found) = assignment(&trimmed[..i], byte, rest) {
                return Some(found);
            }
        } else if TOKEN_START[byte as usize]
            && (i == 0 || !token_byte(bytes[i - 1]))
            && !bytes[..i].ends_with(b"$")
            && !bytes[..i].ends_with(b"${")
            && let Some(found) = token(&trimmed[i..])
        {
            return Some(found);
        }
    }
    None
}

fn secret(detector: &str, label: &str) -> SecretMatch {
    SecretMatch {
        detector: detector.into(),
        label: label.into(),
    }
}

fn token_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')
}

fn is_reference(value: &str) -> bool {
    value.starts_with(['$', '<', '{']) || (value.starts_with('%') && value.ends_with('%'))
}

fn has_url_password(url: &str) -> bool {
    let authority = url
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\''))
        .next()
        .unwrap_or_default();
    let Some((credentials, host)) = authority.rsplit_once('@') else {
        return false;
    };
    !host.is_empty()
        && credentials
            .split_once(':')
            .is_some_and(|(_, password)| !password.is_empty() && !is_reference(password))
}

fn assignment(lhs: &str, separator: u8, rhs: &str) -> Option<SecretMatch> {
    // Accept shell/.env names and quoted JSON or YAML fields, never a whole log line.
    let key = lhs
        .trim_end_matches([' ', '\t'])
        .trim_end_matches(['"', '\''])
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()?;
    let (prefix, last) = key.rsplit_once('_').unwrap_or(("", key));
    let password = last.eq_ignore_ascii_case("password")
        || (!prefix.is_empty() && last.eq_ignore_ascii_case("pass"));
    let matches = password
        || last.eq_ignore_ascii_case("token")
        || last.eq_ignore_ascii_case("secret")
        || key.eq_ignore_ascii_case("AWS_SECRET_ACCESS_KEY")
        || (last.eq_ignore_ascii_case("key")
            && prefix.rsplit('_').next().is_some_and(|p| {
                p.eq_ignore_ascii_case("api") || p.eq_ignore_ascii_case("secret")
            }));
    let spaced = lhs.ends_with([' ', '\t']) || rhs.starts_with([' ', '\t']);
    let rhs = rhs.trim_start_matches([' ', '\t']);
    if key.eq_ignore_ascii_case("authorization") {
        // An explicit header gives us stronger evidence than "Bearer" in prose.
        let end = rhs
            .bytes()
            .take(7)
            .position(|b| matches!(b, b' ' | b'\t'))?;
        let scheme = &rhs[..end];
        let value = &rhs[end + 1..];
        if scheme.eq_ignore_ascii_case("basic") && has_auth_value(value, 8) {
            return Some(secret("basic_auth", "Basic Authorization"));
        }
        if scheme.eq_ignore_ascii_case("bearer") && has_auth_value(value, 12) {
            return Some(secret("bearer_token", "Bearer Token"));
        }
    }
    if !matches {
        return None;
    }

    let value = match rhs.chars().next()? {
        quote @ ('"' | '\'') => rhs[1..].split(quote).next()?,
        _ => rhs
            .split(|c: char| {
                c.is_whitespace() || matches!(c, ';' | ',' | '&' | '"' | '\'' | ')' | '}' | ']')
            })
            .next()?,
    };
    if is_reference(value) || value.len() < (if password { 8 } else { 12 }) {
        return None;
    }
    if !rhs.starts_with(['"', '\'']) && is_code(value, &rhs[value.len()..], spaced) {
        return None;
    }
    // Avoid prose such as "password: instructions for ..." while accepting
    // a standalone long ASCII password or an explicitly quoted passphrase.
    if separator == b':'
        && prefix.is_empty()
        && !rhs.starts_with(['"', '\''])
        && value.chars().all(char::is_alphabetic)
    {
        let rest = rhs[value.len()..].trim_start_matches([' ', '\t']);
        if !password
            || !value.is_ascii()
            || value.len() < 12
            || !(rest.is_empty() || rest.starts_with(['\r', '\n']))
        {
            return None;
        }
    }
    Some(SecretMatch {
        detector: "env_secret".into(),
        label: format!("Env Secret ({key})"),
    })
}

/// Source code names a secret far more often than it holds one, as in
/// `token = request.headers.get("x-token")` or `password: Option<String>`.
fn is_code(value: &str, rest: &str, spaced: bool) -> bool {
    let path = value.split(['(', '[', '<']).next().unwrap_or_default();
    let called = path.len() < value.len();
    path.len() >= 4
        && !path.starts_with(|c: char| c.is_ascii_digit())
        && path.bytes().all(|b| {
            b.is_ascii_alphabetic()
                || matches!(b, b'_' | b'.' | b':')
                || (called && spaced && b.is_ascii_digit())
        })
        && (called
            || path.contains(['.', ':'])
            || (spaced && rest.starts_with([';', ',', ')'])))
}

fn has_auth_value(value: &str, min_len: usize) -> bool {
    value
        .trim_start_matches([' ', '\t'])
        .bytes()
        .take_while(|&b| token_byte(b) || matches!(b, b'.' | b'~' | b'+' | b'/' | b'='))
        .take(min_len)
        .count()
        == min_len
}

// Skip ordinary words without iterating the provider list at each word boundary.
const TOKEN_START: [bool; 256] = {
    let mut starts = [false; 256];
    starts[b'A' as usize] = true; // AWS
    starts[b'e' as usize] = true; // JWT
    starts[b'b' as usize] = true; // Bearer
    starts[b'B' as usize] = true;
    let mut i = 0;
    while i < KNOWN_PREFIXES.len() {
        starts[KNOWN_PREFIXES[i].0.as_bytes()[0] as usize] = true;
        i += 1;
    }
    starts
};

fn token(text: &str) -> Option<SecretMatch> {
    if text.len() < 20 {
        return None;
    }
    if text.as_bytes()[..6].eq_ignore_ascii_case(b"bearer")
        && matches!(text.as_bytes()[6], b' ' | b'\t')
        && has_auth_value(&text[7..], 16)
    {
        return Some(secret("bearer_token", "Bearer Token"));
    }

    // Every remaining built-in token begins with at least ten token characters.
    if !text.as_bytes()[..10].iter().all(|&b| token_byte(b)) {
        return None;
    }

    if (text.starts_with("AKIA") || text.starts_with("ASIA"))
        && text.as_bytes()[4..20]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && !text
            .as_bytes()
            .get(20)
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        return Some(secret("aws_access_key", "AWS Access Key ID"));
    }

    if text.starts_with("eyJ") {
        let mut rest = text;
        for i in 0..3 {
            let n = rest.bytes().take_while(|&b| token_byte(b)).count();
            if n < 10 {
                return None;
            }
            rest = &rest[n..];
            if i < 2 {
                rest = rest.strip_prefix('.')?;
            }
        }
        if text.len() - rest.len() >= 40 {
            return Some(secret("jwt", "JWT Token"));
        }
    }

    for &(prefix, min_len, detector, label) in KNOWN_PREFIXES {
        if text.starts_with(prefix)
            && text.len() >= min_len
            && text.as_bytes()[prefix.len()..min_len]
                .iter()
                .all(|&b| token_byte(b))
            // Names in code, such as `npm_package_dependencies`, are all lowercase.
            && text[prefix.len()..]
                .bytes()
                .take_while(|&b| token_byte(b))
                .any(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Some(secret(detector, label));
        }
    }
    None
}

pub fn detect_secret_with_policy(
    text: &str,
    privacy: &crate::PrivacyConfig,
) -> Option<SecretMatch> {
    if !privacy.secret_detection {
        return None;
    }
    detect_secret(text, &privacy.secret_patterns)
}

/// Detect exported kopipe Vault (`kopipe-vk1:<hex>`) or Sync (`kopipe-sk1:<hex>`) keys.
/// Always active regardless of `privacy.secret_detection`.
pub fn contains_kopipe_key(text: &str) -> bool {
    detect_kopipe_key(text).is_some()
}

fn detect_kopipe_key(text: &str) -> Option<SecretMatch> {
    [
        ("kopipe-vk1:", "kopipe_vault_key", "kopipe Vault Key"),
        ("kopipe-sk1:", "kopipe_sync_key", "kopipe Sync Key"),
    ]
    .into_iter()
    .find(|(prefix, ..)| {
        text.match_indices(prefix).any(|(at, _)| {
            let key = &text.as_bytes()[at + prefix.len()..];
            key.iter().take_while(|b| b.is_ascii_hexdigit()).count() >= 32
        })
    })
    .map(|(_, detector, label)| secret(detector, label))
}

/// Keep Vault and Sync key inputs out of history even when automatic token detection is off.
/// A pipeline can include a literal on the left of `--stdin` or `--key-stdin`.
fn contains_vault_input(text: &str) -> bool {
    let has_flag = text.contains("--value")
        || text.contains("--stdin")
        || text.contains("--key");
    if !has_flag {
        return false;
    }
    let mut words = text
        .split_ascii_whitespace()
        .map(|word| word.trim_matches(['"', '\'', '`']))
        .filter(|word| !matches!(*word, "" | "--json" | "--" | "\\"));
    while let Some(word) = words.next() {
        let file = word.rsplit(['/', '\\']).next().unwrap_or_default();
        if file.eq_ignore_ascii_case("kopipe") || file.eq_ignore_ascii_case("kopipe.exe") {
            let mut rest = words.clone();
            let first = rest.next();
            let second = rest.next();
            let third = rest.next();
            let is_secret_cmd =
                matches!((first, second), (Some("secret"), Some("add" | "import-key")));
            let is_sync_key_cmd =
                matches!((first, second, third), (Some("sync"), Some("key"), Some("import")));
            let is_sync_init = matches!((first, second), (Some("sync"), Some("init")));
            if is_secret_cmd || is_sync_key_cmd {
                return words.any(|w| {
                    matches!(w, "--stdin" | "--value") || w.starts_with("--value=")
                });
            }
            if is_sync_init {
                return words.any(|w| {
                    matches!(w, "--key" | "--key-stdin") || w.starts_with("--key=")
                });
            }
        }
    }
    false
}

pub fn contains_private_command(text: &str) -> bool {
    contains_kopipe_key(text)
        || crate::contains_bundle_reference(text)
        || contains_vault_input(text)
}

/// Hidden attributes and entity-encoded tokens are not visible in the plain-text preview.
pub fn contains_sensitive_html(html: &str, patterns: &[String]) -> bool {
    let check = |text: &str| contains_private_command(text) || detect_secret(text, patterns).is_some();
    check(html) || (html.contains('&') && check(&crate::decode_html_entities(html)))
}

/// Inspect the same free-form input at capture, sharing and history read time.
pub fn contains_secret(text: &str, privacy: &crate::PrivacyConfig) -> bool {
    contains_kopipe_key(text)
        || contains_vault_input(text)
        || detect_secret_with_policy(text, privacy).is_some()
}

const KNOWN_PREFIXES: &[(&str, usize, &str, &str)] = &[
    ("sk-ant-", 24, "anthropic_key", "Anthropic API Key"),
    ("sk-proj-", 24, "openai_key", "OpenAI Project Key"),
    ("sk_live_", 20, "stripe_key", "Stripe Live Key"),
    ("rk_live_", 20, "stripe_key", "Stripe Restricted Key"),
    ("sk-", 24, "openai_key", "API Secret Key (sk-)"),
    ("xai-", 24, "xai_key", "xAI API Key"),
    ("github_pat_", 30, "github_token", "GitHub Fine-Grained PAT"),
    ("glpat-", 24, "gitlab_token", "GitLab Personal Token"),
    ("ghp_", 30, "github_token", "GitHub Personal Token"),
    ("gho_", 30, "github_token", "GitHub OAuth Token"),
    ("ghs_", 30, "github_token", "GitHub Server Token"),
    ("ghu_", 30, "github_token", "GitHub User Token"),
    ("AIza", 35, "google_api_key", "Google API Key"),
    ("xoxb-", 24, "slack_token", "Slack Bot Token"),
    ("xoxp-", 24, "slack_token", "Slack User Token"),
    ("npm_", 24, "npm_token", "npm Access Token"),
    ("hf_", 24, "huggingface_token", "HuggingFace Token"),
    ("gsk_", 24, "groq_key", "Groq API Key"),
];

/// Inspect OCR text extracted from a screenshot for secrets (API keys, tokens)
/// or PII (email addresses). Returns human-readable warning labels.
pub fn detect_sensitive_in_ocr(text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(m) = detect_secret(trimmed, &[])
            && !findings.contains(&m.label)
        {
            findings.push(m.label);
        }
        for tok in trimmed.split_whitespace() {
            let clean = tok.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '@' | '.' | '_' | '-' | '+'));
            if let Some((local, domain)) = clean.split_once('@')
                && !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !findings.iter().any(|f| f == "Email Address")
            {
                findings.push("Email Address".to_string());
            }
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_match_the_same_word_in_either_script_or_half_typed() {
        for (label, queries) in [
            ("密碼：郵箱", &["密码", "密碼", "邮箱"][..]),
            ("은행 비밀번호", &["ㅂ", "비ㅁ", "비미", "비밀버", "행 비밀"]),
            ("スマホの暗証番号", &["すまほ", "暗証"]),
            ("AWS access key", &["aws access", " KEY ", ""]),
            ("ΚΩΔΙΚΟΣ", &["ΚΩΔΙΚΟΣ"]),
        ] {
            let secret = SecretSummary {
                id: Ulid::new(),
                label: label.into(),
                detector: "manual".into(),
                masked_preview: String::new(),
                source_app: None,
                pinned: false,
                created_at_ms: 0,
                expires_at_ms: None,
            };
            for query in queries {
                assert!(secret.matches(query), "{query} in {label}");
            }
            assert!(!secret.matches("access aws"));
        }
    }

    #[test]
    fn detects_common_api_keys_and_masks_them() {
        let openai = "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz";
        let m = detect_secret(openai, &[]).expect("should detect openai key");
        assert_eq!(m.detector, "openai_key");
        let masked = mask_secret(openai);
        assert!(masked.starts_with("sk-proj-"));
        assert!(masked.ends_with("wxyz"));
        assert!(!masked.contains("1234567890"));

        let gh = "ghp_1234567890abcdef1234567890abcdef1234";
        assert_eq!(detect_secret(gh, &[]).unwrap().detector, "github_token");

        let aws = "AKIAIOSFODNN7EXAMPLE";
        assert_eq!(detect_secret(aws, &[]).unwrap().detector, "aws_access_key");

        let env = "export MY_API_KEY=supersecretvalue12345";
        assert_eq!(detect_secret(env, &[]).unwrap().detector, "env_secret");

        assert!(detect_secret("hello world normal text", &[]).is_none());
    }

    #[test]
    fn partial_previews_require_a_single_complete_token() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.abcd1234567890";
        assert_eq!(mask_secret(jwt), "eyJ••••••7890");
        assert_eq!(mask_secret(&format!("{jwt}.abcd")), "••••••••");
        assert_eq!(mask_secret("AKIAIOSFODNN7EXAMPLE-abcd"), "••••••••");
    }

    #[test]
    fn masks_embedded_and_inline_private_keys_without_echoing_the_first_line() {
        for value in [
            "password:abcd\n-----BEGIN RSA PRIVATE KEY-----\nmaterial",
            "-----BEGIN PRIVATE KEY-----material-----END PRIVATE KEY-----",
        ] {
            assert_eq!(mask_secret(value), "••••••••");
        }
    }

    #[test]
    fn masks_short_values_and_embedded_credentials_in_full() {
        for value in [
            "sk-proj-abcd",
            "password:abcd",
            "password=秘密です",
            "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz token=abcd",
        ] {
            assert_eq!(mask_secret(value), "••••••••");
        }
    }

    #[test]
    fn checks_embedded_secrets_under_the_active_policy() {
        let mut privacy = crate::PrivacyConfig::default();
        privacy.secret_patterns.push("internal-only".into());
        for text in [
            "go internal-only build",
            "cargo test\nexport BUILD_TOKEN=abcdef123456789",
            "deploy --key 'sk-demo-1234567890abcdef1234567890'",
        ] {
            privacy.secret_detection = true;
            assert!(contains_secret(text, &privacy));
            privacy.secret_detection = false;
            assert!(!contains_secret(text, &privacy));
        }
        assert!(!contains_secret("cargo test", &crate::PrivacyConfig::default()));
    }

    #[test]
    fn finds_literal_credentials_inside_configuration_commands_and_logs() {
        for text in [
            "AWS_SECRET_ACCESS_KEY=abcdEFGH0123456789+/abcdEFGH0123456789ab",
            "note token=ghp_0123456789abcdefghijklmnopqrstuv",
            "deploy log\nexport BUILD_TOKEN=abcdef123456789\nsuccess",
            "DB_PASS='password123' run",
            "BUILD_TOKEN=abcdefghijklmn run",
            "password: 'abc def ghi'",
            "curl -H 'Authorization: Bearer abc123XYZ-789' -I https://example.invalid",
            "password: s3cret-123",
            "password: longexamplepassword",
            r#"{"password": "a test passphrase"}"#,
            "curl -H 'aUtHoRiZaTiOn: bEARer abcdef0123456789' https://example.invalid",
            "Authorization:\tBasic YWJjZGVmZ2g6aWpr",
            "postgres://user:pass@localhost/db",
            "接続先は https://user:pa%24%24@host.invalid:8080/path です",
            "git clone https://oauth2:glpat-1234567890abcdefghij@git.invalid/repo",
            "note (glpat-1234567890abcdefghij)",
            "任意の値は「sk-proj-1234567890123456789012」です",
            "copy id=AKIAIOSFODNN7EXAMPLE;",
            "JWT: eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.abcd1234567890.",
        ] {
            assert!(detect_secret(text, &[]).is_some(), "{text}");
            assert!(
                contains_secret(text, &crate::PrivacyConfig::default()),
                "{text}"
            );
        }
    }

    #[test]
    fn leaves_references_normal_urls_and_prose_in_history() {
        for text in [
            "export GH_TOKEN=${GITHUB_TOKEN}",
            "export GH_TOKEN=\"$GITHUB_TOKEN\"",
            "AWS_SECRET_ACCESS_KEY=$(get_password)",
            "DB_PASS=%DATABASE_PASSWORD%",
            "password: {{DATABASE_PASSWORD}}",
            "Authorization: Bearer ${MY_LONG_API_TOKEN}",
            "postgres://user:${DB_PASSWORD}@host.invalid/db",
            "https://name@example.invalid/path",
            "https://example.invalid:8080/u/me@example.invalid",
            "https://example.invalid?q=mailto:user@example.invalid",
            "git@host.invalid:example/repo.git",
            "Change your password: follow these instructions",
            "My password: instructions for changing it",
            "password: 設定してください",
            "token: authentication",
            "export APP_TOKEN=$npm_config_extra_long_variable",
            "API token: authentication is optional.",
            "説明文の中で password や token を使います。",
            "cargo test --workspace\nBUILD_TOKEN=abc\nrun again",
            "a-task-with-a-lot-of-hyphenated-words",
            "note: thisisnotghp_1234567890abcdef1234567890abcdef",
            "sk-short, then a long string of unrelated words",
            "const token = request.headers.get(\"x-token\");",
            "let token = generateAccessToken(user);",
            "let token = base64_encode(raw);",
            "let password = config.database.password.clone();",
            "let api_key = providedApiKey;",
            "password = os.environ[\"DB_PASSWORD\"]",
            "connect(password=os.environ[\"DB_PASSWORD\"])",
            "access_token = response.json()",
            "const API_KEY = process.env.OPENAI_API_KEY",
            "pub access_token: Option<String>,",
            ".sk-toggleable__label-arrow {",
            "hf_hub_download_with_retries(1)",
            "npm_package_dependencies_react",
        ] {
            assert!(detect_secret(text, &[]).is_none(), "{text}");
            assert!(
                !contains_secret(text, &crate::PrivacyConfig::default()),
                "{text}"
            );
        }
    }

    #[test]
    fn still_finds_values_that_look_a_little_like_code() {
        for text in [
            "DB_PASSWORD=hunter2(secret",
            "password: hunter2.secret.word",
            "Server=db;Password=correcthorsebattery;",
            "api_key = 9f8e7d6c5b4a3f2e1d0c",
            "token = \"request.headers.get\"",
        ] {
            assert!(detect_secret(text, &[]).is_some(), "{text}");
        }
        // Some providers use letters only.
        assert!(detect_secret(&format!("hf_{}", "AbCdEf".repeat(6)), &[]).is_some());
    }

    #[test]
    fn detects_custom_patterns() {
        let m = detect_secret("corp_tok_abcdef123456", &["corp_tok_".to_string()])
            .expect("should match custom pattern");
        assert_eq!(m.detector, "custom_pattern");
        assert_eq!(m.label, "Custom Secret");
    }

    #[test]
    fn excludes_kopipe_exported_keys_and_import_commands_even_with_detection_disabled() {
        let off = crate::PrivacyConfig {
            secret_detection: false,
            ..Default::default()
        };
        let vk = format!("kopipe-vk1:{}", "a1".repeat(32));
        let sk = format!("kopipe-sk1:{}", "b2".repeat(32));
        for sample in [
            vk.as_str(),
            sk.as_str(),
            "printf '%s' 'x' | kopipe secret import-key --stdin",
            "printf '%s' 'x' | kopipe sync key import --stdin",
            "kopipe sync init --client omarchy --key-stdin",
        ] {
            assert!(contains_private_command(sample), "private_command: {sample}");
            assert!(contains_secret(sample, &off), "contains_secret(off): {sample}");
        }
        // Short doc placeholders must NOT trigger false positives.
        assert!(!contains_kopipe_key("Run kopipe sync init to get kopipe-sk1:..."));
        assert!(!contains_secret("kopipe-vk1:<64-hex>", &off));
    }
}
