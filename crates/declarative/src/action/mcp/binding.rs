//! Binds the yes of a person to the headers of the question. The question has only their names, so nobody sees a secret, and the saved
//! state has only the key of the check.

use agent_framework_core::types::{Error, ErrorKind, Result};
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;
use uuid::Uuid;

use crate::workflow::Place;

/// Where the key is in the shared state of the run.
const KEY: &str = "_declarative_mcp_header_binding_key";

/// The length of the key as hexadecimal digits.
const KEY_LENGTH: usize = 64;

fn invalid() -> Error {
    let text = "Invalid MCP approval header binding state.";
    Error::new(ErrorKind::InvalidValue, text)
}

fn key(ctx: &Place) -> Result<Option<String>> {
    let key: Option<serde_json::Value> = ctx.get_state(KEY)?;
    let Some(key) = key else {
        return Ok(None);
    };
    let is_digit = |one: char| matches!(one, '0'..='9' | 'a'..='f');
    let key = key.as_str().ok_or_else(invalid)?;
    if key.len() != KEY_LENGTH || !key.chars().all(is_digit) {
        return Err(invalid());
    }
    Ok(Some(key.to_owned()))
}

/// The check over the id of the question and the headers. The case of a name and the order of different names have no meaning.
fn check(key: &str, request_id: &str, headers: &[(String, String)]) -> Result<Hmac<Sha256>> {
    let mut headers: Vec<_> = headers
        .iter()
        .map(|(name, value)| (name.to_lowercase(), value))
        .collect();
    headers.sort_by(|(one, _), (other, _)| one.cmp(other));
    let text = serde_json::to_vec(&(request_id, headers))?;
    let mut check = Hmac::<Sha256>::new_from_slice(key.as_bytes()).map_err(|_| invalid())?;
    check.update(&text);
    Ok(check)
}

/// Makes the check for a question, and the key with the first one.
pub(super) fn bind(ctx: &Place, request_id: &str, headers: &[(String, String)]) -> Result<String> {
    let key = if let Some(key) = key(ctx)? {
        key
    } else {
        // Each id has 122 random bits.
        let key = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        ctx.set_state(KEY, &key)?;
        key
    };
    let check = check(&key, request_id, headers)?.finalize().into_bytes();
    let digits = check.iter().flat_map(|byte| [byte >> 4, byte & 15]);
    let digits = digits.filter_map(|digit| char::from_digit(digit.into(), 16));
    Ok(digits.collect())
}

/// True when the headers are the ones of the question. Without a key or a check nobody knows it, so it is false.
pub(super) fn is_same(
    ctx: &Place,
    request_id: &str,
    headers: &[(String, String)],
    binding: Option<&str>,
) -> Result<bool> {
    let (Some(key), Some(binding)) = (key(ctx)?, binding) else {
        return Ok(false);
    };
    let bytes = binding.as_bytes().chunks(2).map(|digits| {
        let digits = std::str::from_utf8(digits).ok()?;
        u8::from_str_radix(digits, 16).ok()
    });
    let Some(bytes) = bytes.collect::<Option<Vec<u8>>>() else {
        return Ok(false);
    };
    Ok(check(&key, request_id, headers)?
        .verify_slice(&bytes)
        .is_ok())
}
