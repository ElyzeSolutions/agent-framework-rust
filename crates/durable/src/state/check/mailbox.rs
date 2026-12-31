//! The answers of finished turns, and the receipts that prove that a turn finished.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use super::super::json::{object, one_of, required};
use super::{Instant, check_identifier, check_response};
use crate::invalid;

/// The fields that an answer and its receipt share.
struct Completion<'a> {
    record: &'a JsonMap,
    outcome: &'a str,
    completed: Instant,
    expires: Option<Instant>,
}

impl<'a> Completion<'a> {
    fn read(value: &'a Value, key: &str, name: &str) -> Result<Self> {
        let record = object(value, name)?;
        let id = required(record, "correlationId", name)?;
        required(record, "outcome", name)?;
        let completed = required(record, "completedAt", name)?;
        check_identifier(id, &format!("{name}.correlationId"))?;
        if id != key {
            return Err(invalid(format!(
                "{name}.correlationId must equal its map key exactly."
            )));
        }
        let outcome = one_of(
            record.get("outcome"),
            &["succeeded", "failed"],
            &format!("{name}.outcome"),
        )?;
        let completed = Instant::read(completed, &format!("{name}.completedAt"))?;
        let expires = record.get("resultExpiresAt");
        let expires = expires
            .map(|at| Instant::read(at, &format!("{name}.resultExpiresAt")))
            .transpose()?;
        if expires.as_ref().is_some_and(|expires| *expires < completed) {
            return Err(invalid(format!(
                "{name}.resultExpiresAt must not precede completedAt."
            )));
        }
        Ok(Self {
            record,
            outcome,
            completed,
            expires,
        })
    }
}

pub(super) fn check(data: &JsonMap) -> Result<()> {
    let results = object(
        required(data, "terminalResults", "data")?,
        "terminalResults",
    )?;
    let receipts = object(
        required(data, "completionReceipts", "data")?,
        "completionReceipts",
    )?;
    for key in results.keys() {
        check_identifier(&Value::from(key.as_str()), "terminalResults key")?;
        if !receipts.contains_key(key) {
            return Err(invalid(
                "Every terminal result requires a matching completion receipt.",
            ));
        }
    }
    for (key, value) in receipts {
        check_identifier(&Value::from(key.as_str()), "completionReceipts key")?;
        let receipt = Completion::read(value, key, "receipt")?;
        let state = one_of(
            receipt.record.get("resultState"),
            &["available", "unavailable"],
            "receipt.resultState",
        )?;
        match (state, results.get(key)) {
            ("unavailable", Some(_)) => {
                return Err(invalid(
                    "An unavailable receipt must not have a terminal result.",
                ));
            }
            ("unavailable", None) => check_unavailable(&receipt)?,
            (_, None) => {
                return Err(invalid(
                    "An available receipt requires a matching terminal result.",
                ));
            }
            (_, Some(result)) => check_available(&receipt, result, key)?,
        }
    }
    Ok(())
}

fn check_unavailable(receipt: &Completion<'_>) -> Result<()> {
    let at = required(receipt.record, "resultUnavailableAt", "receipt")?;
    let at = Instant::read(at, "receipt.resultUnavailableAt")?;
    if at < receipt.completed
        || receipt
            .expires
            .as_ref()
            .is_some_and(|expires| at < *expires)
    {
        return Err(invalid(
            "resultUnavailableAt must not precede completion or stored expiry.",
        ));
    }
    Ok(())
}

fn check_available(receipt: &Completion<'_>, result: &Value, key: &str) -> Result<()> {
    if receipt.record.contains_key("resultUnavailableAt") {
        return Err(invalid(
            "An available receipt must not contain resultUnavailableAt.",
        ));
    }
    let result = Completion::read(result, key, "result")?;
    if (result.outcome, &result.completed, &result.expires)
        != (receipt.outcome, &receipt.completed, &receipt.expires)
    {
        return Err(invalid(
            "Result and receipt must agree on outcome, completion instant, and optional expiry instant.",
        ));
    }
    let response = required(result.record, "response", "result")?;
    check_response(object(response, "terminal response")?)?;
    match (result.outcome, result.record.get("error")) {
        ("failed", None) => Err(invalid("failed result requires error.")),
        ("failed", Some(error)) => check_error(object(error, "terminal error")?),
        (_, Some(_)) => Err(invalid(
            "A succeeded result must not contain error, including null.",
        )),
        (_, None) => Ok(()),
    }
}

fn check_error(error: &JsonMap) -> Result<()> {
    let code = required(error, "code", "terminal error")?;
    let message = required(error, "message", "terminal error")?;
    check_identifier(code, "error.code")?;
    let is_valid = (message.as_str())
        .is_some_and(|text| !text.trim().is_empty() && text.chars().count() <= 16_384);
    if is_valid {
        return Ok(());
    }
    Err(invalid(
        "error.message must be a nonblank string of 1 to 16384 code points.",
    ))
}
