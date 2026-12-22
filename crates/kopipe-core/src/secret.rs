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

impl From<&SecretItem> for SecretSummary {
    fn from(item: &SecretItem) -> Self {
        Self {
            id: item.id,
            label: item.label.clone(),
            detector: item.detector.clone(),
            masked_preview: item.masked_preview.clone(),
            source_app: item.source_app.clone(),
            pinned: item.pinned,
            created_at_ms: item.created_at_ms,
            expires_at_ms: item.expires_at_ms,
        }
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
    if trimmed.contains("PRIVATE KEY-----") {
        let first_line = trimmed.lines().next().unwrap_or("-----BEGIN PRIVATE KEY-----");
        return format!("{first_line} ••••••");
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let prefix_len = if trimmed.starts_with("sk-proj-") {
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
    let prefix: String = chars.iter().take(prefix_len.min(chars.len() - 4)).collect();
    let suffix: String = chars.iter().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{prefix}••••••{suffix}")
}

/// Detect whether copied text looks like an API key, token, JWT, private key, or matches custom patterns.
pub fn detect_secret(text: &str, custom_patterns: &[String]) -> Option<SecretMatch> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Custom user-configured patterns (prefix or substring match)
    for pat in custom_patterns {
        let p = pat.trim();
        if !p.is_empty() && trimmed.contains(p) {
            return Some(SecretMatch {
                detector: "custom_pattern".to_string(),
                label: format!("Custom Secret ({p})"),
            });
        }
    }

    // 2. PEM private keys
    if trimmed.contains("-----BEGIN ") && trimmed.contains("PRIVATE KEY-----") {
        return Some(SecretMatch {
            detector: "private_key".to_string(),
            label: "Private Key (PEM)".to_string(),
        });
    }

    // 3. Authorization Bearer header
    if let Some(rest) = trimmed.strip_prefix("Bearer ").or_else(|| trimmed.strip_prefix("Authorization: Bearer "))
        && rest.trim().len() >= 16
        && !rest.trim().contains(char::is_whitespace)
    {
        return Some(SecretMatch {
            detector: "bearer_token".to_string(),
            label: "Bearer Token".to_string(),
        });
    }

    // Single-token checks (no whitespace inside)
    if !trimmed.contains(char::is_whitespace) {
        let known_prefixes: &[(&str, usize, &str, &str)] = &[
            ("sk-ant-", 24, "anthropic_key", "Anthropic API Key"),
            ("sk-proj-", 24, "openai_key", "OpenAI Project Key"),
            ("sk_live_", 20, "stripe_key", "Stripe Live Key"),
            ("rk_live_", 20, "stripe_key", "Stripe Restricted Key"),
            ("sk-", 24, "openai_key", "API Secret Key (sk-)"),
            ("xai-", 24, "xai_key", "xAI API Key"),
            ("github_pat_", 30, "github_token", "GitHub Fine-Grained PAT"),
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
        for &(prefix, min_len, detector, label) in known_prefixes {
            if trimmed.starts_with(prefix) && trimmed.len() >= min_len {
                return Some(SecretMatch {
                    detector: detector.to_string(),
                    label: label.to_string(),
                });
            }
        }

        // AWS Access Key ID: AKIA / ASIA + 16 uppercase alphanumeric chars
        if (trimmed.starts_with("AKIA") || trimmed.starts_with("ASIA"))
            && trimmed.len() == 20
            && trimmed.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            return Some(SecretMatch {
                detector: "aws_access_key".to_string(),
                label: "AWS Access Key ID".to_string(),
            });
        }

        // JWT: 3 dot-separated base64url segments starting with eyJ
        if trimmed.starts_with("eyJ") && trimmed.len() >= 40 {
            let parts: Vec<&str> = trimmed.split('.').collect();
            if parts.len() == 3
                && parts[0].len() >= 10
                && parts[1].len() >= 10
                && parts[2].len() >= 10
                && parts.iter().all(|p| {
                    p.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                })
            {
                return Some(SecretMatch {
                    detector: "jwt".to_string(),
                    label: "JWT Token".to_string(),
                });
            }
        }
    }

    // 4. Env var assignments like `export OPENAI_API_KEY=...` or `DATABASE_PASSWORD=...`
    if trimmed.lines().count() == 1
        && let Some((lhs, rhs)) = trimmed.split_once('=')
    {
        let key = lhs.trim().strip_prefix("export ").unwrap_or(lhs.trim()).trim();
        let val = rhs.trim().trim_matches('"').trim_matches('\'');
        let upper = key.to_ascii_uppercase();
        if val.len() >= 12
            && !val.contains(char::is_whitespace)
            && (upper.ends_with("_API_KEY")
                || upper.ends_with("_SECRET")
                || upper.ends_with("_SECRET_KEY")
                || upper.ends_with("_TOKEN")
                || upper.ends_with("_PASSWORD"))
        {
            return Some(SecretMatch {
                detector: "env_secret".to_string(),
                label: format!("Env Secret ({key})"),
            });
        }
    }

    None
}

/// Check free-form input such as a terminal transcript before saving or sharing.
/// User patterns are substring checks, so only the whole text needs them.
pub fn contains_secret(text: &str, privacy: &crate::PrivacyConfig) -> bool {
    privacy.secret_detection
        && (detect_secret(text, &privacy.secret_patterns).is_some()
            || text.lines().any(|line| detect_secret(line, &[]).is_some())
            || text.split_whitespace().any(|word| {
                word.len() >= 16
                    && detect_secret(word.trim_matches(['\'', '"', ',', ';']), &[]).is_some()
            }))
}

/// Inspect OCR text extracted from a screenshot for secrets (API keys, tokens)
/// or PII (email addresses). Returns human-readable warning labels.
pub fn detect_sensitive_in_ocr(text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(m) = detect_secret(trimmed, &[]) {
            if !findings.contains(&m.label) {
                findings.push(m.label);
            }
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
    fn detects_custom_patterns() {
        let m = detect_secret("corp_tok_abcdef123456", &["corp_tok_".to_string()])
            .expect("should match custom pattern");
        assert_eq!(m.detector, "custom_pattern");
    }
}
