//! How the kept result of a step is found again.

use std::any::TypeId;
use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::Value;

use crate::graph::{canonical, sha256};

const PREFIX: &str = "v2::";

/// What a step says about itself.
pub(super) struct Identity<'a> {
    pub(super) name: &'a str,
    pub(super) version: &'a str,
    pub(super) code: TypeId,
    /// The key of the author, or `None` for the hash of the input.
    pub(super) key: Option<String>,
}

/// Counts the calls of this run.
#[derive(Default)]
pub(super) struct Calls {
    names: HashMap<String, (TypeId, String)>,
    times: HashMap<String, usize>,
    used: HashSet<String>,
}

impl Calls {
    /// The key of the next call of a step with this input.
    pub(super) fn next(&mut self, step: &Identity<'_>, input: &Value) -> Result<String> {
        let Identity { name, version, .. } = *step;
        let code = (step.code, version.to_owned());
        if *self.names.entry(name.to_owned()).or_insert(code.clone()) != code {
            return Err(invalid(format!(
                "Two different steps have the name '{name}'. Give each step of a workflow a name of its own."
            )));
        }
        if let Some(key) = &step.key {
            if key.is_empty() {
                let text = format!("The key of step '{name}' must be a non-empty string.");
                return Err(invalid(text));
            }
            let key = encode(&["explicit", name, version, &sha256(key)], None);
            if !self.used.insert(key.clone()) {
                return Err(invalid(format!(
                    "Step '{name}' has a duplicate replay key in this run. Each key must stand for exactly one call."
                )));
            }
            return Ok(key);
        }
        let parts = ["auto", name, version, &sha256(&canonical(input))];
        let times = self.times.entry(encode(&parts, None)).or_default();
        let key = encode(&parts, Some(*times));
        *times += 1;
        Ok(key)
    }
}

fn encode(parts: &[&str], times: Option<usize>) -> String {
    let mut parts: Vec<Value> = parts.iter().map(|part| Value::from(*part)).collect();
    parts.extend(times.map(Value::from));
    format!("{PREFIX}{}", Value::from(parts))
}

struct Parts {
    kind: String,
    name: String,
    version: String,
    times: Option<usize>,
}

fn decode(key: &str) -> Option<Parts> {
    let json: Value = serde_json::from_str(key.strip_prefix(PREFIX)?).ok()?;
    let texts = json.as_array()?.iter().map(Value::as_str);
    let texts: Vec<Option<&str>> = texts.collect();
    let (texts, times) = match (texts.as_slice(), json.get(4)) {
        ([Some("auto"), rest @ .., None], Some(times)) => {
            (rest, Some(usize::try_from(times.as_u64()?).ok()?))
        }
        ([Some("explicit"), rest @ ..], None) => (rest, None),
        _ => return None,
    };
    let [Some(name), Some(version), Some(_)] = texts else {
        return None;
    };
    Some(Parts {
        kind: json.get(0)?.as_str()?.to_owned(),
        name: (*name).to_owned(),
        version: (*version).to_owned(),
        times,
    })
}

/// Refuses a key that this crate did not write.
pub(super) fn check(key: &str) -> Result<()> {
    if decode(key).is_some() {
        return Ok(());
    }
    Err(Error::new(
        ErrorKind::WorkflowCheckpoint,
        format!(
            "Corrupted step cache entry in checkpoint: key={key:?}. The checkpoint may be from an incompatible version or corrupted."
        ),
    ))
}

/// Refuses to run a step again when its result is there, but from another version of the step.
pub(super) fn check_version<'a>(key: &str, kept: impl Iterator<Item = &'a String>) -> Result<()> {
    let Some(own) = decode(key) else {
        return Ok(());
    };
    let mut others = kept.filter_map(|key| decode(key));
    let other = others.any(|other| {
        other.kind == own.kind
            && other.name == own.name
            && other.times == own.times
            && other.version != own.version
    });
    if !other {
        return Ok(());
    }
    Err(invalid(format!(
        "Checkpoint cache for step '{}' was created by a different step definition. Start a new run or restore a checkpoint created \
         by the current workflow version.",
        own.name
    )))
}

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}
