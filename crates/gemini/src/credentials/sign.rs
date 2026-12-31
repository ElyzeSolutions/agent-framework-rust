//! A service account proves who it is with a signed text.

use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_core::Secret;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::json;

use super::CredentialsError;
use super::file::ServiceAccount;

/// How long the signed text is good, in seconds. Google allows one hour.
const LIFETIME: u64 = 3600;

pub(super) fn assertion(account: &ServiceAccount, scope: &str) -> Result<Secret, CredentialsError> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or_default(|time| time.as_secs());
    let mut header = json!({"alg": "RS256", "typ": "JWT"});
    if let (Some(id), Some(header)) = (&account.private_key_id, header.as_object_mut()) {
        header.insert("kid".to_owned(), id.as_str().into());
    }
    let claims = json!({
        "iss": account.client_email,
        "scope": scope,
        "aud": account.token_uri,
        "iat": now,
        "exp": now + LIFETIME,
    });
    let encoded = |value: &serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let text = format!("{}.{}", encoded(&header), encoded(&claims));
    let pair = key(account.private_key.expose())?;
    let mut signature = vec![0; pair.public_modulus_len()];
    pair.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        text.as_bytes(),
        &mut signature,
    )
    .map_err(|_| CredentialsError::new("The private key of the service account cannot sign."))?;
    Ok(format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature)).into())
}

fn key(pem: &str) -> Result<RsaKeyPair, CredentialsError> {
    let lines = pem.lines().map(str::trim);
    let text: String = lines.filter(|line| !line.starts_with("-----")).collect();
    let pair = STANDARD.decode(text).ok();
    let pair = pair.and_then(|der| RsaKeyPair::from_pkcs8(&der).ok());
    let unreadable = "The private key of the service account is not an RSA key in the form PKCS#8.";
    pair.ok_or_else(|| CredentialsError::new(unreadable))
}
