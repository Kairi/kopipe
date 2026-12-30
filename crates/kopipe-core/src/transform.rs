use crate::base64;
use anyhow::{Result, ensure};
use std::fmt::Write;
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextTransform {
    StripUrlTracking,
    UrlEncode,
    UrlDecode,
    JsonPretty,
    JsonMinify,
    Base64Encode,
    Base64Decode,
    SingleLine,
    TrimDedent,
    QuoteLines,
}

impl TextTransform {
    pub fn apply(&self, input: &str) -> Result<String> {
        Ok(match self {
            Self::StripUrlTracking => {
                let mut url = http_url(input)?;
                let Some(query) = url.query() else {
                    return Ok(input.to_owned());
                };
                // Keep the spelling, order and duplicates of unrelated query fields.
                let kept = query
                    .split('&')
                    .filter(|field| {
                        !url::form_urlencoded::parse(field.as_bytes())
                            .any(|(k, _)| tracking_key(&k))
                    })
                    .collect::<Vec<_>>()
                    .join("&");
                if kept == query {
                    return Ok(input.to_owned());
                }
                url.set_query((!kept.is_empty()).then_some(&kept));
                url.into()
            }
            Self::UrlEncode => {
                let mut out = String::with_capacity(input.len());
                for byte in input.bytes() {
                    if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                        out.push(byte as char);
                    } else {
                        write!(out, "%{byte:02X}")?;
                    }
                }
                out
            }
            Self::UrlDecode => {
                let mut out = Vec::with_capacity(input.len());
                let mut bytes = input.bytes();
                while let Some(byte) = bytes.next() {
                    if byte == b'%' {
                        let mut digit = || {
                            bytes
                                .next()
                                .and_then(|b| (b as char).to_digit(16))
                                .ok_or_else(|| anyhow::anyhow!("Invalid percent escape"))
                        };
                        out.push((digit()? * 16 + digit()?) as u8);
                    } else {
                        out.push(byte);
                    }
                }
                String::from_utf8(out)?
            }
            Self::JsonPretty | Self::JsonMinify => {
                let value: serde_json::Value = serde_json::from_str(input)?;
                if *self == Self::JsonPretty {
                    serde_json::to_string_pretty(&value)?
                } else {
                    serde_json::to_string(&value)?
                }
            }
            Self::Base64Encode => base64::encode(input.as_bytes()),
            Self::Base64Decode => {
                let bytes = base64::decode(input)?;
                // The shared decoder accepts internal padding and nonzero pad bits.
                ensure!(
                    base64::encode(&bytes) == input.trim(),
                    "Invalid base64 padding"
                );
                String::from_utf8(bytes)?
            }
            Self::SingleLine => input.split_whitespace().collect::<Vec<_>>().join(" "),
            Self::TrimDedent => {
                let mut lines = input.lines().filter(|s| !s.trim().is_empty());
                let first = lines.next().unwrap_or_default();
                let mut indent = &first[..first.len() - first.trim_start().len()];
                for line in lines {
                    if indent.is_empty() {
                        break;
                    }
                    let shared = indent
                        .chars()
                        .zip(line.chars())
                        .take_while(|(a, b)| a == b)
                        .map(|(c, _)| c.len_utf8())
                        .sum::<usize>();
                    indent = &indent[..shared];
                }
                input
                    .lines()
                    .map(|line| line.strip_prefix(indent).unwrap_or(line).trim_end())
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Self::QuoteLines => input
                .lines()
                .map(|s| format!("> {s}"))
                .collect::<Vec<_>>()
                .join("\n"),
        })
    }

    pub fn is_applicable(&self, input: &str) -> bool {
        if input.is_empty() {
            return false;
        }
        match self {
            Self::StripUrlTracking => {
                input.contains('?')
                    && http_url(input)
                        .is_ok_and(|url| url.query_pairs().any(|(key, _)| tracking_key(&key)))
            }
            Self::JsonPretty | Self::JsonMinify => {
                serde_json::from_str::<serde_json::Value>(input).is_ok()
            }
            Self::Base64Decode => !input.trim().is_empty() && self.apply(input).is_ok(),
            Self::UrlDecode => input.contains('%') && self.apply(input).is_ok(),
            Self::SingleLine | Self::TrimDedent => self.apply(input).is_ok_and(|s| s != input),
            Self::UrlEncode | Self::Base64Encode | Self::QuoteLines => true,
        }
    }
}

fn http_url(input: &str) -> Result<Url> {
    let text = input.trim();
    ensure!(!text.contains(char::is_whitespace), "Expected a single URL");
    let url = Url::parse(text)?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "Expected an HTTP(S) URL"
    );
    Ok(url)
}

fn tracking_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key.starts_with("utm_")
        || matches!(
            key.as_str(),
            "fbclid"
                | "gclid"
                | "dclid"
                | "msclkid"
                | "mc_cid"
                | "mc_eid"
                | "igshid"
                | "si"
                | "ref_src"
                | "ref_url"
                | "spm"
        )
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultiJoinMode {
    #[default]
    Newline,
    Comma,
    Space,
    MarkdownBullets,
    CodeBlock,
}

pub fn join_texts(items: &[&str], mode: MultiJoinMode) -> String {
    if items.is_empty() {
        return String::new();
    }
    match mode {
        MultiJoinMode::Newline => items.join("\n"),
        MultiJoinMode::Comma => items.join(", "),
        MultiJoinMode::Space => items.join(" "),
        MultiJoinMode::MarkdownBullets => items
            .iter()
            .map(|item| format!("- {}", item.replace('\n', "\n  ")))
            .collect::<Vec<_>>()
            .join("\n"),
        MultiJoinMode::CodeBlock => format!("```\n{}\n```", items.join("\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::{TextTransform::*, *};

    #[test]
    fn removes_only_tracking_fields_from_http_urls() {
        let clean = "https://Example.com";
        assert_eq!(StripUrlTracking.apply(clean).unwrap(), clean);
        let url = "https://example.com/p?UTM_medium=x&tag=a%20b&si=x&tag=2&flag&%67clid=x#frag";
        assert!(StripUrlTracking.is_applicable(url));
        assert_eq!(
            StripUrlTracking.apply(url).unwrap(),
            "https://example.com/p?tag=a%20b&tag=2&flag#frag"
        );
        for key in [
            "utm_test", "fbclid", "gclid", "dclid", "msclkid", "mc_cid", "mc_eid", "igshid", "si",
            "ref_src", "ref_url", "spm",
        ] {
            let url = format!("http://example.com/?{key}=foo#ok");
            assert!(StripUrlTracking.is_applicable(&url));
            assert_eq!(
                StripUrlTracking.apply(&url).unwrap(),
                "http://example.com/#ok"
            );
        }
        for url in [
            "ftp://a/?si=2",
            "https://a/?sit=2#?si=2",
            "text?fbclid=2",
            "https://a/?si=2 with notes",
        ] {
            assert!(!StripUrlTracking.is_applicable(url));
        }
    }

    #[test]
    fn encodings_round_trip_utf8_and_reject_malformed_input() {
        let text = "日 +&/?#%~";
        assert_eq!(
            UrlEncode.apply(text).unwrap(),
            "%E6%97%A5%20%2B%26%2F%3F%23%25~"
        );
        assert_eq!(UrlDecode.apply("a+b%20c").unwrap(), "a+b c");
        for (encode, decode) in [(UrlEncode, UrlDecode), (Base64Encode, Base64Decode)] {
            let encoded = encode.apply(text).unwrap();
            assert!(decode.is_applicable(&encoded));
            assert_eq!(decode.apply(&encoded).unwrap(), text);
        }
        for (transform, bad) in [
            (UrlDecode, "%"),
            (UrlDecode, "%FF"),
            (UrlDecode, "%XX"),
            (Base64Decode, "aA==aQ=="),
            (Base64Decode, "/w=="),
            (Base64Decode, "not base64"),
            (JsonPretty, "{bad}"),
            (JsonMinify, "bad"),
        ] {
            assert!(!transform.is_applicable(bad));
            assert!(transform.apply(bad).is_err());
        }
    }

    #[test]
    fn formats_json_and_multiline_text() {
        let json = r#"{"x":1}"#;
        assert!(JsonPretty.is_applicable(json));
        let pretty = JsonPretty.apply(json).unwrap();
        assert_eq!(pretty, "{\n  \"x\": 1\n}");
        assert_eq!(JsonMinify.apply(&pretty).unwrap(), json);
        assert_eq!(SingleLine.apply("  a\t\nb  c  ").unwrap(), "a b c");
        assert_eq!(
            TrimDedent.apply("  a  \r\n \n    b\t\n  c").unwrap(),
            "a\n\n  b\nc"
        );
        assert_eq!(TrimDedent.apply("　a\n　 b").unwrap(), "a\n b");
        assert_eq!(QuoteLines.apply("a\r\n\nb").unwrap(), "> a\n> \n> b");
    }

    #[test]
    fn joins_in_input_order() {
        use MultiJoinMode::*;
        assert_eq!(MultiJoinMode::default(), Newline);
        for (mode, expected) in [
            (Newline, "b\na"),
            (Comma, "b, a"),
            (Space, "b a"),
            (MarkdownBullets, "- b\n- a"),
            (CodeBlock, "```\nb\na\n```"),
        ] {
            assert_eq!(join_texts(&["b", "a"], mode), expected);
            assert!(join_texts(&[], mode).is_empty());
        }
    }
}
