//! Signature Version 4: which text is signed, and with which key.

use std::fmt::Write as _;
use std::time::SystemTime;

use agent_framework_transport::short_time;
use hmac::digest::InvalidLength;
use hmac::{Hmac, KeyInit as _, Mac as _};
use http::header::{AUTHORIZATION, CONTENT_TYPE};
use http::{HeaderMap, HeaderValue, Method};
use sha2::{Digest as _, Sha256};

use crate::Credentials;

const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// What a signature needs beside the request itself.
pub(crate) struct Signer<'a> {
    pub(crate) credentials: &'a Credentials,
    pub(crate) region: &'a str,
    pub(crate) service: &'a str,
    /// The name of the host, with the port when it is not the usual one.
    pub(crate) host: &'a str,
    pub(crate) time: SystemTime,
}

/// The parts of a request that are signed.
pub(crate) struct Parts<'a> {
    pub(crate) method: &'a Method,
    /// The path as it goes over the wire, with a slash at the start.
    pub(crate) path: &'a str,
    /// The query as it goes over the wire, without the question mark.
    pub(crate) query: &'a str,
    pub(crate) body: &'a [u8],
}

/// Why a request cannot be signed. The keys are never in the text.
#[derive(Debug)]
pub(crate) struct NotSigned(pub(crate) &'static str);

impl From<InvalidLength> for NotSigned {
    fn from(_: InvalidLength) -> Self {
        Self("the secret key has a wrong length")
    }
}

impl Signer<'_> {
    /// Adds the time, the token of the session and the signature to the headers.
    pub(crate) fn sign(&self, parts: &Parts<'_>, headers: &mut HeaderMap) -> Result<(), NotSigned> {
        let time = short_time(self.time);
        let day = time.get(..8).unwrap_or_default();
        headers.insert("x-amz-date", value(&time)?);
        headers.remove("x-amz-security-token");
        if let Some(token) = &self.credentials.session_token {
            headers.insert("x-amz-security-token", secret(token.expose())?);
        }

        let (names, lines) = self.headers(headers)?;
        let request = format!(
            "{}\n{}\n{}\n{lines}\n{names}\n{}",
            parts.method,
            encoded_again(parts.path),
            sorted(parts.query),
            hex(&Sha256::digest(parts.body)),
        );
        let scope = format!("{day}/{}/{}/aws4_request", self.region, self.service);
        let text = format!(
            "{ALGORITHM}\n{time}\n{scope}\n{}",
            hex(&Sha256::digest(request))
        );
        let first = format!("AWS4{}", self.credentials.secret_access_key.expose());
        let mut key = mac(first.as_bytes(), day)?;
        for part in [self.region, self.service, "aws4_request"] {
            key = mac(&key, part)?;
        }
        let signature = hex(&mac(&key, &text)?);
        let id = &self.credentials.access_key_id;
        let line = format!(
            "{ALGORITHM} Credential={id}/{scope}, SignedHeaders={names}, Signature={signature}"
        );
        headers.insert(AUTHORIZATION, secret(&line)?);
        Ok(())
    }

    /// The names and the lines of the signed headers. Another header can change on its way, for example in a proxy, so it is left out.
    fn headers(&self, headers: &HeaderMap) -> Result<(String, String), NotSigned> {
        let mut all = vec![("host", self.host.to_owned())];
        for name in headers.keys() {
            if name != CONTENT_TYPE && !name.as_str().starts_with("x-amz-") {
                continue;
            }
            let mut texts = Vec::new();
            for value in headers.get_all(name) {
                let text = value.to_str();
                let text = text.map_err(|_| NotSigned("a header has a letter outside of ASCII"))?;
                texts.push(text.split_ascii_whitespace().collect::<Vec<_>>().join(" "));
            }
            all.push((name.as_str(), texts.join(",")));
        }
        all.sort_unstable();
        let names: Vec<_> = all.iter().map(|(name, _)| *name).collect();
        let mut lines = String::new();
        for (name, value) in &all {
            // Writing to a text never fails.
            let _ = writeln!(lines, "{name}:{value}");
        }
        Ok((names.join(";"), lines))
    }
}

/// All services but one want the path encoded a second time: `%3A` is signed as `%253A`.
fn encoded_again(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn sorted(query: &str) -> String {
    let pairs = query.split('&').filter(|pair| !pair.is_empty());
    let mut pairs: Vec<_> = pairs
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .collect();
    pairs.sort_unstable();
    let pairs = pairs.iter().map(|(name, value)| format!("{name}={value}"));
    pairs.collect::<Vec<_>>().join("&")
}

fn mac(key: &[u8], text: &str) -> Result<[u8; 32], InvalidLength> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key)?;
    mac.update(text.as_bytes());
    Ok(mac.finalize().into_bytes().into())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn value(text: &str) -> Result<HeaderValue, NotSigned> {
    HeaderValue::from_str(text)
        .map_err(|_| NotSigned("a key has a letter that a header cannot have"))
}

fn secret(text: &str) -> Result<HeaderValue, NotSigned> {
    let mut value = value(text)?;
    value.set_sensitive(true);
    Ok(value)
}
