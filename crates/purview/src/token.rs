//! Reads who asks from a token.

use agent_framework_core::types::{Error, ErrorKind, Result};
use base64::Engine as _;
use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use serde::Deserialize;

use crate::PurviewFailure;

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// Who asks, as the token says it. Nobody checks the signature here: the service does it with each request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenInfo {
    /// The id of the person. The token of an application has none.
    pub user_id: Option<String>,
    /// The id of the tenant.
    pub tenant_id: Option<String>,
    /// The id of the application.
    pub client_id: Option<String>,
}

#[derive(Deserialize)]
struct Claims {
    oid: Option<String>,
    idtyp: Option<String>,
    tid: Option<String>,
    appid: Option<String>,
}

impl TokenInfo {
    /// Reads the claims of a token.
    ///
    /// # Errors
    ///
    /// The token is not a JWT. The error has no part of the token.
    pub fn read(token: &str) -> Result<Self> {
        let payload = token.split('.').nth(1).ok_or_else(wrong_token)?;
        let claims = BASE64.decode(payload).map_err(|_| wrong_token())?;
        let claims: Claims = serde_json::from_slice(&claims).map_err(|_| wrong_token())?;
        let some = |text: Option<String>| text.filter(|text| !text.is_empty());
        let is_person = claims.idtyp.as_deref() == Some("user");
        Ok(Self {
            user_id: some(claims.oid).filter(|_| is_person),
            tenant_id: some(claims.tid),
            client_id: some(claims.appid),
        })
    }

    /// True when a person signed in, and not an application.
    #[must_use]
    pub fn is_user_token(&self) -> bool {
        self.user_id.is_some()
    }
}

fn wrong_token() -> Error {
    Error::new(ErrorKind::InvalidValue, "Invalid JWT token format")
        .with_detail(PurviewFailure::Request)
}
