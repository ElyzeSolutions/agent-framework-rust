//! The signature of a request to Amazon, version 4.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_transport::TransportRequest;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST, InvalidHeaderValue};
use http::{HeaderValue, Uri};
use sha2::{Digest as _, Sha256};

use super::keys::AwsKeys;

const DATE: &str = "x-amz-date";
const TOKEN: &str = "x-amz-security-token";
const BLOCK: usize = 64;

/// Where the request goes.
pub(super) struct Target<'a> {
    /// The address before the path of the request.
    pub(super) address: &'a Uri,
    pub(super) region: &'a str,
    pub(super) service: &'a str,
}

pub(super) fn sign(
    request: &mut TransportRequest,
    target: &Target<'_>,
    keys: &AwsKeys,
    now: SystemTime,
) -> Result<(), InvalidHeaderValue> {
    let time = timestamp(now);
    let day = time.get(..8).unwrap_or_default();
    request.headers.insert(DATE, HeaderValue::from_str(&time)?);
    if let Some(token) = &keys.session_token {
        let mut token = HeaderValue::from_str(token)?;
        token.set_sensitive(true);
        request.headers.insert(TOKEN, token);
    }
    let host = target.address.authority().map_or("", |host| host.as_str());
    let mut headers = String::new();
    let mut names = Vec::new();
    // The names are in alphabetical order.
    for name in [CONTENT_TYPE.as_str(), HOST.as_str(), DATE, TOKEN] {
        let own = request
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok());
        let own = if name == HOST.as_str() {
            Some(host)
        } else {
            own
        };
        if let Some(value) = own {
            let _ = writeln!(headers, "{name}:{}", value.trim());
            names.push(name);
        }
    }
    let names = names.join(";");
    let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
    let folder = target.address.path().trim_end_matches('/');
    let path = format!("{folder}/{}", path.trim_start_matches('/'));
    let canonical = format!(
        "{}\n{}\n{}\n{headers}\n{names}\n{}",
        request.method,
        // The service encodes the path that it received one more time.
        encoded_path(&path),
        sorted(query),
        hex(&Sha256::digest(&request.body)),
    );
    let scope = format!("{day}/{}/{}/aws4_request", target.region, target.service);
    let text = format!(
        "AWS4-HMAC-SHA256\n{time}\n{scope}\n{}",
        hex(&Sha256::digest(&canonical))
    );
    let first = format!("AWS4{}", keys.secret_key);
    let parts = [day, target.region, target.service, "aws4_request", &text];
    let signature = parts
        .iter()
        .fold(first.into_bytes(), |key, part| hmac(&key, part.as_bytes()));
    let value = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={}",
        keys.access_key,
        hex(&signature)
    );
    let mut value = HeaderValue::from_str(&value)?;
    value.set_sensitive(true);
    request.headers.insert(AUTHORIZATION, value);
    Ok(())
}

fn encoded_path(path: &str) -> String {
    let parts: Vec<_> = path.split('/').map(super::encoded).collect();
    parts.join("/")
}

fn sorted(query: &str) -> String {
    let mut parts: Vec<_> = query.split('&').filter(|part| !part.is_empty()).collect();
    parts.sort_unstable();
    parts.join("&")
}

fn hmac(key: &[u8], text: &[u8]) -> Vec<u8> {
    let short;
    let key = if key.len() > BLOCK {
        short = Sha256::digest(key);
        short.as_slice()
    } else {
        key
    };
    let pad = |fill: u8| {
        let key = key.iter().copied().chain(std::iter::repeat(0));
        key.take(BLOCK).map(|byte| byte ^ fill).collect::<Vec<_>>()
    };
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(text);
    let outer = Sha256::new().chain_update(pad(0x5c));
    outer.chain_update(inner.finalize()).finalize().to_vec()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The time in the form `20150830T123600Z`.
fn timestamp(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // The calendar repeats each 400 years. In a year that starts in March, the odd day of a leap year is the last one.
    let shifted = days + 719_468;
    let (era, day) = (shifted / 146_097, shifted % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    let year = year + era * 400 + next;
    let (hour, minute, second) = (rest / 3_600, rest / 60 % 60, rest % 60);
    format!("{year:04}{month:02}{date:02}T{hour:02}{minute:02}{second:02}Z")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use http::Method;

    use super::*;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    #[test]
    fn writes_the_time() {
        for (seconds, expected) in [
            (0, "19700101T000000Z"),
            (951_782_399, "20000228T235959Z"),
            (951_782_400, "20000229T000000Z"),
            (1_440_938_160, "20150830T123600Z"),
            (1_798_761_599, "20261231T235959Z"),
            (4_107_542_400, "21000301T000000Z"),
        ] {
            assert_eq!(timestamp(at(seconds)), expected);
        }
    }

    /// The example `get-vanilla` of Amazon.
    #[test]
    fn signs_the_known_example() {
        let mut request = TransportRequest::new(Method::GET, "", Vec::new());
        let address = Uri::from_static("https://example.amazonaws.com/");
        let target = Target {
            address: &address,
            region: "us-east-1",
            service: "service",
        };
        let keys = AwsKeys::new("AKIDEXAMPLE", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY");
        sign(&mut request, &target, &keys, at(1_440_938_160)).unwrap();
        assert_eq!(
            request.headers[AUTHORIZATION],
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=host;x-amz-date, \
             Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
    }
}
