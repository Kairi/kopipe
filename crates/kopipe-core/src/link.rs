//! What a copied link points to, and which links may be opened without asking.
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};
use url::Host;
pub use url::Url;

/// What a page says about itself. Every field is empty when the page said nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Blob hash of the page's picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

impl LinkInfo {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Found anywhere in the address, also inside longer words.
const RISKY_PARTS: &[&str] = &[
    "token", "password", "passwd", "passcode", "login", "logon", "logout", "signin", "signup",
    "signout", "oauth", "unsub", "optout", "confirm", "verif", "activat", "invit", "secret",
    "credential", "session", "signature", "apikey", "withdraw", "onetime",
];
/// Common inside harmless words, so these count only as a whole word.
const RISKY_WORDS: &[&str] = &[
    "auth", "sso", "saml", "otp", "mfa", "2fa", "pwd", "sid", "sig", "key", "jwt", "magic", "reset",
    "recover", "recovery", "delete", "remove", "cancel", "approve", "accept", "reject", "decline",
    "validate", "authorize", "callback", "ticket", "nonce", "click", "rsvp",
];
const PRIVATE_SUFFIXES: &[&str] = &[
    "local", "localhost", "internal", "intranet", "lan", "home", "corp", "private", "arpa", "test",
    "invalid", "onion", "ts.net",
];
const LONGEST_PLAIN_ID: usize = 40;

/// Whether kopipe may open this link on its own. Opening one can use up a
/// sign-in link, confirm a request, or reach a device on the local network.
pub fn link_prefetch_allowed(link: &str) -> bool {
    Url::parse(link.trim()).is_ok_and(|url| {
        is_public_site(&url)
            && !url.query().is_some_and(|query| query.contains('@') || query.contains("%40"))
            && !names_a_risky_action(&url)
    })
}

/// A web address on a named public site, without a sign-in or an unusual port.
pub fn is_public_site(url: &Url) -> bool {
    let Some(Host::Domain(host)) = url.host() else { return false };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let private = !host.contains('.')
        || PRIVATE_SUFFIXES
            .iter()
            .any(|suffix| host.strip_suffix(suffix).is_some_and(|rest| rest.ends_with('.')));
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && !private
}

fn names_a_risky_action(url: &Url) -> bool {
    // Decoding also reveals an address that another one carries as a parameter.
    url::form_urlencoded::parse(url.as_str().as_bytes()).any(|(name, value)| {
        [name, value].iter().any(|text| {
            let lower = text.to_ascii_lowercase();
            let joined: String = lower.chars().filter(|c| !matches!(c, '-' | '_')).collect();
            RISKY_PARTS.iter().any(|part| joined.contains(part))
                || lower
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|word| RISKY_WORDS.contains(&word))
                || text
                    .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
                    .any(is_long_random_id)
        })
    })
}

fn is_long_random_id(id: &str) -> bool {
    id.len() > LONGEST_PLAIN_ID
        && id.contains(|c: char| c.is_ascii_uppercase())
        && id.contains(|c: char| c.is_ascii_lowercase())
        && id.contains(|c: char| c.is_ascii_digit())
}

/// Whether an address is on the public internet. A public name can still
/// resolve to a device on the local network.
pub fn is_public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && matches!(b, 18 | 19)))
        }
        IpAddr::V6(v6) => {
            let parts = v6.segments();
            let embedded = |high: u16, low: u16| {
                let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
                is_public_address(Ipv4Addr::new(a, b, c, d).into())
            };
            match parts {
                // NAT64 and 6to4 addresses lead to the IPv4 address inside them.
                [0x64, 0xff9b, 0, 0, 0, 0, high, low] => embedded(high, low),
                [0x2002, high, low, ..] => embedded(high, low),
                [0x2001, 0 | 0xdb8, ..] => false,
                _ => parts[0] & 0xe000 == 0x2000,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_ordinary_pages_without_asking() {
        for link in [
            "https://github.com/Kairi/kopipe",
            "https://github.com/a/b/commit/0f8e7d6c5b4a39281706f5e4d3c2b1a001234567",
            "http://example.com/authors/tokyo?lang=ja&page=2#top",
            " https://ja.wikipedia.org/wiki/%E6%97%A5%E6%9C%AC ",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf",
            "https://www.youtube.com/@handle/videos",
            "https://clickhouse.com/docs/keys",
        ] {
            assert!(link_prefetch_allowed(link), "{link}");
        }
    }

    #[test]
    fn leaves_links_that_act_or_carry_access_to_the_user() {
        for link in [
            "https://example.com/login",
            "https://login.example.com/",
            "https://example.com/mail/unsubscribe?u=1",
            "https://example.com/sign-in",
            "https://example.com/a?access_token=1",
            "https://example.com/reset/abc",
            "https://example.com/%75nsubscribe",
            "https://example.com/r?next=https%3A%2F%2Fother.example.com%2Fauth%2Fx",
            "https://example.com/?email=a%40example.com",
            "https://example.com/AbCdEfGhIjKlMnOpQrStUvWxYz0123456789AbCdEfGh",
            "https://user@example.com/",
            "https://example.com:8443/",
            "ftp://example.com/",
            "file:///etc/hosts",
            "not a link",
        ] {
            assert!(!link_prefetch_allowed(link), "{link}");
        }
    }

    #[test]
    fn never_opens_local_devices_by_name_or_address() {
        for link in [
            "http://localhost/",
            "http://printer/",
            "http://nas.local/",
            "http://wiki.corp./",
            "http://host.tail1234.ts.net/",
            "http://127.0.0.1/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://192.168.1.1/",
            "http://8.8.8.8/",
            "http://[::1]/",
        ] {
            assert!(!link_prefetch_allowed(link), "{link}");
        }
        for (address, public) in [
            ("8.8.8.8", true),
            ("100.64.0.1", false),
            ("10.1.2.3", false),
            ("169.254.169.254", false),
            ("0.0.0.0", false),
            ("255.255.255.255", false),
            ("2606:4700:4700::1111", true),
            ("::1", false),
            ("::ffff:10.0.0.1", false),
            ("fd00::1", false),
            ("fe80::1", false),
            ("64:ff9b::8.8.8.8", true),
            ("64:ff9b::10.0.0.1", false),
            ("2002:7f00:1::", false),
        ] {
            assert_eq!(is_public_address(address.parse().unwrap()), public, "{address}");
        }
    }
}
