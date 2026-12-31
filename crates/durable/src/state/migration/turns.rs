//! The proof of the old deployment about its finished turns.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::inputs::envelope;
use crate::invalid;
use crate::state::check::check_identifier;

/// The finished turns for the new state.
#[derive(Default)]
pub(super) struct Turns {
    pub evidence: Option<String>,
    pub results: JsonMap,
    pub receipts: JsonMap,
}

impl Turns {
    /// Reads the list. The answers can be read until `expires`.
    pub(super) fn read(evidence: &Value, digest: &str, expires: &str) -> Result<Self> {
        let is_known = |fields: &JsonMap| {
            fields.len() == 4
                && ["sourceDigest", "evidenceId", "complete", "results"]
                    .iter()
                    .all(|name| fields.contains_key(*name))
        };
        let fields = evidence.as_object().filter(|fields| is_known(fields));
        let fields = fields.ok_or_else(|| {
            invalid("Completion evidence requires exactly sourceDigest, evidenceId, complete and results.")
        })?;
        let id = envelope(fields, digest, "Completion evidence")?;
        let results = fields.get("results").and_then(Value::as_array);
        let results = results.ok_or_else(|| {
            invalid(
                "Completion evidence results must be a list of original shared terminal results.",
            )
        })?;
        let mut turns = Self {
            evidence: Some(id),
            ..Self::default()
        };
        for result in results {
            turns.add(result, expires)?;
        }
        Ok(turns)
    }

    fn add(&mut self, result: &Value, expires: &str) -> Result<()> {
        let result = result.as_object().ok_or_else(|| {
            invalid("Completion evidence results must contain canonical shared terminal result objects.")
        })?;
        let id = result.get("correlationId").unwrap_or(&Value::Null);
        check_identifier(id, "Completion evidence correlationId")?;
        let id = id.as_str().unwrap_or_default();
        if self.results.contains_key(id) {
            return Err(invalid(
                "Completion evidence contains a duplicate correlationId.",
            ));
        }
        if result.contains_key("resultExpiresAt") {
            return Err(invalid(
                "Completion evidence must not contain resultExpiresAt, including null.",
            ));
        }
        let field = |name: &str| result.get(name).cloned().unwrap_or_default();
        let is_failed = field("outcome") == "failed";
        let evidence = Evidence::of(&field("response"));
        if evidence.is_message_about_an_answer {
            return Err(invalid(
                "Completion evidence requires original terminal results, not availability acknowledgements.",
            ));
        }
        if evidence.is_failed && !is_failed {
            return Err(invalid(
                "Completion evidence outcome conflicts with its response failure evidence.",
            ));
        }
        let receipt = json!({
            "correlationId": id,
            "outcome": field("outcome"),
            "completedAt": field("completedAt"),
            "resultExpiresAt": expires,
            "resultState": "available",
        });
        let mut result = result.clone();
        result.insert("resultExpiresAt".to_owned(), expires.into());
        self.results.insert(id.to_owned(), result.into());
        self.receipts.insert(id.to_owned(), receipt);
        Ok(())
    }

    /// Each answer in the conversation must be in the list, and an error there cannot be a success in the list.
    pub(super) fn check_conversation(&self, history: &[Value]) -> Result<()> {
        for entry in history {
            let kind = entry.get("$type").and_then(Value::as_str);
            let is_error = kind == Some("errorResponse");
            if !is_error && kind != Some("response") {
                continue;
            }
            let id = entry.get("correlationId").unwrap_or(&Value::Null);
            check_identifier(id, "Legacy response correlationId")?;
            let result = id.as_str().and_then(|id| self.results.get(id));
            let result = result.ok_or_else(|| {
                invalid("Completion evidence must include every retained response/errorResponse correlationId.")
            })?;
            let is_failed = is_error || Evidence::of(entry).is_failed;
            if is_failed
                && result
                    .get("outcome")
                    .is_none_or(|outcome| outcome != "failed")
            {
                return Err(invalid(
                    "Completion evidence outcome conflicts with retained response failure evidence.",
                ));
            }
        }
        Ok(())
    }
}

/// What an answer in the shared form says about its turn. No sign of a failure is no proof of a success.
struct Evidence {
    is_failed: bool,
    is_message_about_an_answer: bool,
}

impl Evidence {
    fn of(response: &Value) -> Self {
        let properties = response.get("extensionData");
        let status = properties.and_then(|properties| properties.get("durable_status"));
        let status = status.and_then(Value::as_str);
        let mut evidence = Self {
            is_failed: status == Some("error"),
            is_message_about_an_answer: matches!(status, Some("accepted" | "already_completed")),
        };
        let messages = response.get("messages").and_then(Value::as_array);
        for message in messages.into_iter().flatten() {
            // A tool that failed is no failure of the turn.
            if message.get("role").is_some_and(|role| role == "tool") {
                continue;
            }
            let contents = message.get("contents").and_then(Value::as_array);
            for content in contents.into_iter().flatten() {
                if content.get("$type").is_none_or(|kind| kind != "error") {
                    continue;
                }
                let code = content.get("errorCode").and_then(Value::as_str);
                if code == Some("response_expired") {
                    evidence.is_message_about_an_answer = true;
                } else {
                    evidence.is_failed = true;
                }
            }
        }
        evidence
    }
}
