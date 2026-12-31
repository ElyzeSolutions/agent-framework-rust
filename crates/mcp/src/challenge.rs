//! Why a server refused the headers of a person, from its header `WWW-Authenticate`.

use std::fmt;
use std::iter::Peekable;
use std::str::Chars;

use http::HeaderMap;

use crate::secrets::without_values;

/// What a server wants when it refuses the headers of a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RefusalKind {
    /// There is no token, or it is not valid any more (HTTP status 401).
    SignInNeeded,
    /// The token is valid, and it does not have all rights that the request needs (HTTP status 403 with `insufficient_scope`).
    MoreRightsNeeded,
}

/// A server refused a request because of its headers. It did not do the work. All texts are of the server.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Refusal {
    /// What the server wants.
    pub kind: RefusalKind,
    /// The rights that this request needs (`scope`). Ask for them together with the ones that the token has already: the server names only the
    /// ones of this request. Empty: the server does not say it.
    pub scopes: Vec<String>,
    /// Where the server describes how to sign in (`resource_metadata`).
    ///
    /// The address can be anywhere. Before you open it, check that it belongs to the server.
    pub resource_metadata: Option<String>,
    /// The whole header.
    pub challenge: Option<String>,
    /// The headers that the server refused. When you have newer ones already, for example from another connection, give them and ask nobody.
    pub sent: HeaderMap,
}

/// Without the values of the headers, also when the server repeats them.
impl fmt::Debug for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let clean = |text: &String| without_values(text, &self.sent);
        let scopes: Vec<_> = self.scopes.iter().map(clean).collect();
        f.debug_struct("Refusal")
            .field("kind", &self.kind)
            .field("scopes", &scopes)
            .field(
                "resource_metadata",
                &self.resource_metadata.as_ref().map(clean),
            )
            .field("challenge", &self.challenge.as_ref().map(clean))
            .field("sent", &self.sent.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Refusal {
    /// Status 401, with the header when there is one.
    #[must_use]
    pub fn sign_in(challenge: Option<&str>) -> Self {
        Self::read(RefusalKind::SignInNeeded, challenge)
    }

    /// Status 403. `None`: new rights cannot help, because the server does not say that some are missing.
    #[must_use]
    pub fn rights(challenge: &str) -> Option<Self> {
        let error = parameter(challenge, "error")?;
        let kind = RefusalKind::MoreRightsNeeded;
        (error == "insufficient_scope").then(|| Self::read(kind, Some(challenge)))
    }

    /// Says which headers the server refused.
    #[must_use]
    pub fn of(mut self, sent: HeaderMap) -> Self {
        self.sent = sent;
        self
    }

    fn read(kind: RefusalKind, challenge: Option<&str>) -> Self {
        let get = |name| challenge.and_then(|challenge| parameter(challenge, name));
        let scopes = get("scope").unwrap_or_default();
        let scopes = scopes.split(' ').filter(|scope| is_scope(scope));
        Self {
            kind,
            scopes: scopes.map(str::to_owned).collect(),
            resource_metadata: get("resource_metadata"),
            challenge: challenge.map(str::to_owned),
            sent: HeaderMap::new(),
        }
    }
}

/// The signs that RFC 6749 allows.
fn is_scope(scope: &str) -> bool {
    let is_allowed = |byte: u8| matches!(byte, 0x21 | 0x23..=0x5b | 0x5d..=0x7e);
    !scope.is_empty() && scope.bytes().all(is_allowed)
}

/// A parameter of the scheme `Bearer`. The header can have several schemes, and each one has its own parameters.
fn parameter(challenge: &str, wanted: &str) -> Option<String> {
    let mut signs = challenge.chars().peekable();
    let mut is_bearer = false;
    loop {
        while signs
            .next_if(|sign| sign.is_whitespace() || *sign == ',')
            .is_some()
        {}
        signs.peek()?;
        let word = word(&mut signs);
        while signs.next_if(|sign| sign.is_whitespace()).is_some() {}
        if signs.next_if_eq(&'=').is_none() {
            if word.is_empty() {
                // It is a sign that has no place here.
                signs.next();
            } else {
                is_bearer = word.eq_ignore_ascii_case("bearer");
            }
            continue;
        }
        while signs.next_if(|sign| sign.is_whitespace()).is_some() {}
        let value = match signs.next_if_eq(&'"') {
            Some(_) => quoted(&mut signs),
            None => self::word(&mut signs),
        };
        if is_bearer && word.eq_ignore_ascii_case(wanted) {
            return Some(value);
        }
    }
}

fn word(signs: &mut Peekable<Chars<'_>>) -> String {
    let is_end = |sign: &char| sign.is_whitespace() || matches!(sign, ',' | '=' | '"');
    std::iter::from_fn(|| signs.next_if(|sign| !is_end(sign))).collect()
}

/// The text up to the next quote.
fn quoted(signs: &mut Peekable<Chars<'_>>) -> String {
    let mut text = String::new();
    while let Some(sign) = signs.next() {
        match sign {
            '"' => break,
            '\\' => text.extend(signs.next()),
            sign => text.push(sign),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_can_have_several_schemes() {
        let header = r#"Basic realm="a, scope=\"x\"", scope=basic, bEARER error="insufficient_scope",Scope = "read  write bad\"one",
            resource_metadata="https://example.com/.well-known/a?b=c,d", Digest scope="digest""#;
        let refusal = Refusal::rights(header).unwrap();
        assert_eq!(refusal.kind, RefusalKind::MoreRightsNeeded);
        assert_eq!(refusal.scopes, ["read", "write"]);
        let place = "https://example.com/.well-known/a?b=c,d";
        assert_eq!(refusal.resource_metadata.as_deref(), Some(place));
        assert_eq!(refusal.challenge.as_deref(), Some(header));
    }

    #[test]
    fn a_403_without_missing_rights_is_no_question_for_the_program() {
        for header in [
            "",
            "Bearer",
            r#"Bearer error="invalid_token""#,
            r#"Basic error="insufficient_scope""#,
        ] {
            assert_eq!(Refusal::rights(header), None, "{header}");
        }
    }

    #[test]
    fn a_wrong_header_has_an_end() {
        for header in [
            "",
            "=",
            "\"",
            "Bearer =",
            "Bearer scope=",
            "Bearer scope=\"a",
            "Bearer scope=\"a\\",
            ",,, ==\"\"= x",
        ] {
            let refusal = Refusal::sign_in(Some(header));
            assert!(refusal.scopes.len() <= 1, "{header}");
        }
        assert_eq!(Refusal::sign_in(None).scopes, Vec::<String>::new());
    }
}
