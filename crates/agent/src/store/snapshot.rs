//! The file of a session: what goes into it, and what a file can say.

use agent_framework_core::Session;
use agent_framework_core::types::Result;
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

/// The version of the form. The Python version writes and reads the same one.
const VERSION: &str = "1.0";

/// The bytes for a session. An error comes before anything is written.
pub(super) fn write(session: &Session) -> Result<Vec<u8>> {
    let file = json!({
        "type": "session",
        "session_id": session.id(),
        "service_session_id": session.service_id(),
        "state": session.state()?,
        "version": VERSION,
    });
    Ok(serde_json::to_vec(&file)?)
}

/// Why a file is no session.
pub(super) enum Damage {
    /// It is no JSON: a part is missing, or another program wrote it.
    Corrupt(serde_json::Error),
    /// It is JSON, but not of a session that this version can read. The data can still be good for somebody.
    Unknown {
        text: String,
        cause: Option<serde_json::Error>,
    },
}

impl Damage {
    fn unknown(text: impl Into<String>, cause: Option<serde_json::Error>) -> Self {
        let text = text.into();
        Self::Unknown { text, cause }
    }
}

/// The session in a file. The texts of errors go before `in '<path>'`.
pub(super) fn read(bytes: &[u8]) -> Result<Session, Damage> {
    let file: Value = serde_json::from_slice(bytes).map_err(|error| why(bytes, error))?;
    let wrong_schema = |cause| Damage::unknown("The session snapshot has an invalid schema", cause);
    match file.get("version") {
        None => {}
        Some(Value::String(version)) if version == VERSION => {}
        Some(Value::String(version)) => {
            let text =
                format!("Unsupported session snapshot version '{version}' (expected '{VERSION}')");
            return Err(Damage::unknown(text, None));
        }
        Some(_) => return Err(wrong_schema(None)),
    }
    let has_service_id = matches!(
        file.get("service_session_id"),
        Some(Value::Null | Value::String(_) | Value::Object(_))
    );
    if file.get("type") != Some(&Value::from("session")) || !has_service_id {
        return Err(wrong_schema(None));
    }
    if !file.get("state").is_some_and(Value::is_object) {
        let text = "The session snapshot has an invalid schema: the state is no mapping";
        return Err(Damage::unknown(text, None));
    }
    Session::deserialize(file).map_err(|cause| wrong_schema(Some(cause)))
}

/// `serde_json` also refuses good JSON: very deep values, and numbers that are too large. Such a file is not corrupt.
fn why(bytes: &[u8], error: serde_json::Error) -> Damage {
    let is_json = std::str::from_utf8(bytes)
        .is_ok_and(|text| serde_json::from_str::<IgnoredAny>(text).is_ok());
    if is_json {
        Damage::unknown("Failed to restore session state", Some(error))
    } else {
        Damage::Corrupt(error)
    }
}
