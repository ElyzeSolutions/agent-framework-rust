//! Values of the program that go to another agent.

use std::collections::{HashMap, HashSet};
use std::fmt;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use crate::FORWARDED;

/// The largest whole number that the protocol carries exactly: it has only numbers with a floating point.
const MAX_EXACT: u64 = 1 << 53;

/// Metadata for the request of one run. Another agent gets it beside the message.
///
/// Add it with [`Run::value`](agent_framework_core::Run::value).
#[derive(Clone, Default, PartialEq)]
pub struct RequestMetadata(pub JsonMap);

impl fmt::Debug for RequestMetadata {
    /// Only the names: a value can be a key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.0.keys().collect();
        f.debug_tuple("RequestMetadata").field(&names).finish()
    }
}

/// The names of the values that may leave this program. Without names nothing leaves.
#[derive(Debug, Clone, Default)]
pub(super) struct Forwarded {
    /// Values for the tools of the other agent.
    pub tool_values: HashSet<String>,
    /// Values for the model client of the other agent.
    pub client_values: HashSet<String>,
}

impl Forwarded {
    /// The metadata of a request.
    pub(super) fn metadata(&self, values: &Values) -> Result<Option<HashMap<String, Value>>> {
        let mut groups = JsonMap::new();
        for (group, names) in [
            ("function_invocation_kwargs", &self.tool_values),
            ("client_kwargs", &self.client_values),
        ] {
            let all = values.all_json().iter();
            let chosen = all.filter(|(name, _)| names.contains(*name));
            let chosen: JsonMap = chosen
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            if !chosen.is_empty() {
                check(&format!("Forwarded {group}"), chosen.values())?;
                groups.insert(group.to_owned(), chosen.into());
            }
        }
        let mut metadata = HashMap::new();
        if let Some(RequestMetadata(own)) = values.get() {
            check("Request metadata", own.values())?;
            metadata.extend(own.clone());
        }
        if !groups.is_empty() {
            metadata.insert(FORWARDED.to_owned(), groups.into());
        }
        Ok((!metadata.is_empty()).then_some(metadata))
    }
}

fn check<'a>(what: &str, values: impl IntoIterator<Item = &'a Value>) -> Result<()> {
    // A list in place of a recursion, because a value can be deep.
    let mut open: Vec<_> = values.into_iter().collect();
    while let Some(value) = open.pop() {
        match value {
            Value::Array(items) => open.extend(items),
            Value::Object(fields) => open.extend(fields.values()),
            Value::Number(number) => {
                let size = number.as_u64().or(number.as_i64().map(i64::unsigned_abs));
                if size.is_some_and(|size| size > MAX_EXACT) {
                    let message = format!(
                        "{what} must contain only values that protobuf Struct can carry (JSON-compatible, finite numbers, \
                         integers within +/-2**53): integer {number} is outside the exactly representable range"
                    );
                    return Err(Error::new(ErrorKind::AgentInvalidRequest, message));
                }
            }
            Value::Null | Value::Bool(_) | Value::String(_) => {}
        }
    }
    Ok(())
}
