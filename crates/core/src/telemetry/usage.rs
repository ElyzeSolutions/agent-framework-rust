//! Which features of the framework a process used, as a short comment in the header `User-Agent`.
//!
//! The comment has the form `(feat=v1.1000000000000)`. The number has one bit for each feature and nothing else: no name, no text and
//! no count. Only services of Azure get it. The environment variable [`FEATURE_MASK_DISABLED`] turns it off.

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};

use http::Uri;

use super::process;
use super::user_agent::USER_AGENT_DISABLED;
use crate::Settings;

/// The variable that turns the comment off, with the value `true` or `1`.
pub const FEATURE_MASK_DISABLED: &str = "AGENT_FRAMEWORK_FEATURE_MASK_DISABLED";

/// The version of the list of features. It is a part of the token.
pub const FEATURE_LIST_VERSION: u32 = 1;

const START: &str = "(feat=v";

/// The features that were used so far, one bit for each of them.
#[derive(Debug, Default)]
pub struct FeatureMask {
    low: AtomicU64,
    high: AtomicU64,
}

impl FeatureMask {
    /// A mask without any feature.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            low: AtomicU64::new(0),
            high: AtomicU64::new(0),
        }
    }

    /// The mask of this process. All clients share it.
    #[must_use]
    pub const fn process() -> &'static Self {
        &process::whole().features
    }

    /// Says that a feature was used. Returns false for a number above 127: there is no such feature.
    pub fn mark(&self, feature: u8) -> bool {
        let half = match feature {
            0..64 => &self.low,
            64..128 => &self.high,
            _ => return false,
        };
        half.fetch_or(1 << (feature % 64), Ordering::Relaxed);
        true
    }

    /// The token for the header, for example `v1.1000000000000`. `None` when no feature was used.
    #[must_use]
    pub fn token(&self) -> Option<String> {
        let low = self.low.load(Ordering::Relaxed);
        let high = self.high.load(Ordering::Relaxed);
        let mask = u128::from(high) << 64 | u128::from(low);
        (mask != 0).then(|| format!("v{FEATURE_LIST_VERSION}.{mask:x}"))
    }

    /// The same as [`mark`](Self::mark), but nothing happens when the settings turn the token off.
    pub fn mark_unless_disabled(&self, feature: u8, settings: &Settings) {
        // Reading a variable is slower than reading the mask, and most calls come again.
        if !self.has(feature) && feature_mask_is_on(settings) {
            self.mark(feature);
        }
    }

    /// The token, unless the settings turn it off.
    #[must_use]
    pub fn token_unless_disabled(&self, settings: &Settings) -> Option<String> {
        self.token().filter(|_| feature_mask_is_on(settings))
    }

    fn has(&self, feature: u8) -> bool {
        let half = if feature < 64 { &self.low } else { &self.high };
        half.load(Ordering::Relaxed) & (1 << (feature % 64)) != 0
    }
}

/// Notes that this process used a feature, with a number of [`features`](super::features).
///
/// Call it where the feature does its work, not where it is made.
pub fn mark_feature_used(feature: u8) {
    process::current(|process| {
        let settings = Settings::default();
        process.features.mark_unless_disabled(feature, &settings);
    });
}

/// The token of the features that this process used so far.
#[must_use]
pub fn feature_token(settings: &Settings) -> Option<String> {
    process::current(|process| process.features.token_unless_disabled(settings))
}

/// The two switches: the one for the whole `User-Agent`, and the one for the token alone.
fn feature_mask_is_on(settings: &Settings) -> bool {
    !is_true(settings, USER_AGENT_DISABLED) && !is_true(settings, FEATURE_MASK_DISABLED)
}

pub(super) fn is_true(settings: &Settings, name: &str) -> bool {
    let value = settings.text(name);
    value.is_some_and(|value| value.eq_ignore_ascii_case("true") || value == "1")
}

/// Writes the token at the end of a `User-Agent`. An old token is taken out first. Without a token the rest stays as it was.
#[must_use]
pub fn with_token<'a>(user_agent: &'a str, token: Option<&str>) -> Cow<'a, str> {
    let base = without_token(user_agent);
    match token {
        None => base,
        Some(token) if base.is_empty() => format!("(feat={token})").into(),
        Some(token) => format!("{base} (feat={token})").into(),
    }
}

/// Takes each token out of a `User-Agent`, with the space before it. All other bytes stay.
#[must_use]
pub fn without_token(user_agent: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut rest = user_agent;
    let mut is_changed = false;
    // The place in `rest` up to which there is no token.
    let mut from = 0;
    while let Some(place) = rest.get(from..).and_then(|text| text.find(START)) {
        let place = from + place;
        let (before, comment) = rest.split_at(place);
        let is_apart = before.is_empty() && out.is_empty() || before.ends_with(char::is_whitespace);
        match token_length(comment).filter(|_| is_apart || is_changed && before.is_empty()) {
            None => from = place + START.len(),
            Some(length) => {
                out.push_str(before.trim_end());
                rest = comment.get(length..).unwrap_or_default();
                (is_changed, from) = (true, 0);
            }
        }
    }
    if !is_changed {
        return user_agent.into();
    }
    out.push_str(rest);
    out.trim().to_owned().into()
}

/// The length of `(feat=v1.ff)` at the start of the text, when it is a complete token.
fn token_length(comment: &str) -> Option<usize> {
    let inside = comment.strip_prefix(START)?;
    let mask = inside.trim_start_matches(|letter: char| letter.is_ascii_digit());
    let end = mask.strip_prefix('.')?;
    let end = end.trim_start_matches(|letter: char| letter.is_ascii_hexdigit());
    let rest = end.strip_prefix(')')?;
    let is_token = mask.len() < inside.len() && end.len() + 1 < mask.len();
    is_token.then(|| comment.len() - rest.len())
}

/// True for an `https` address whose host is one of `hosts` or below one of them. Only such an address gets the token.
#[must_use]
pub fn is_approved(address: &str, hosts: &[&str]) -> bool {
    let Ok(address) = address.parse::<Uri>() else {
        return false;
    };
    if address.scheme_str() != Some("https") {
        return false;
    }
    let host = address.host().unwrap_or_default();
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    hosts.iter().any(|known| {
        let before = host.strip_suffix(known);
        before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_has_a_bit_for_each_feature() {
        let mask = FeatureMask::new();
        assert_eq!(mask.token(), None);
        assert!(!mask.mark(128));
        assert_eq!(mask.token(), None);
        assert!(mask.mark(0) && mask.mark(0));
        assert_eq!(mask.token().unwrap(), "v1.1");
        assert!(mask.mark(63) && mask.mark(64) && mask.mark(127));
        assert_eq!(mask.token().unwrap(), "v1.80000000000000018000000000000001");
    }

    #[test]
    fn only_a_token_is_taken_out() {
        for (before, after) in [
            ("a/1  (x)  b/2", "a/1  (x)  b/2"),
            ("a/1 (feat=v1.ff)", "a/1"),
            ("a/1  (feat=v1.ff)  b/2", "a/1  b/2"),
            ("(feat=v1.ff)", ""),
            ("(feat=v1.ff) a/1", "a/1"),
            ("a/1 (feat=v1.ff) (feat=v22.0A) b/2", "a/1 b/2"),
            ("a/1(feat=v1.ff)", "a/1(feat=v1.ff)"),
            ("a/1 (feat=v1.)", "a/1 (feat=v1.)"),
            ("a/1 (feat=v1.xy) (feat=v1.1)", "a/1 (feat=v1.xy)"),
            ("a/1 (feat=v1.ff", "a/1 (feat=v1.ff"),
            ("é (feat=v1.ff) ü", "é ü"),
        ] {
            assert_eq!(without_token(before), after, "{before}");
        }
        assert_eq!(with_token("a (feat=v1.1)", Some("v1.3")), "a (feat=v1.3)");
        assert_eq!(with_token("", Some("v1.3")), "(feat=v1.3)");
        assert_eq!(with_token("a  b", None), "a  b");
    }

    #[test]
    fn many_broken_tokens_take_linear_time() {
        let long = "(feat=v1.".repeat(100_000);
        assert_eq!(without_token(&long), long);
    }
}
