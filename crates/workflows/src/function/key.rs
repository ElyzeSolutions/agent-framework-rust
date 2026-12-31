//! How the kept result of a step is found again.

use std::any::TypeId;
use std::collections::{BTreeMap, HashMap, HashSet};

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::place::Kept;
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
    /// The versions of the steps whose results an earlier run kept, by the kind, the name and the number of the call.
    kept: HashMap<Call, Vec<String>>,
    names: HashMap<String, (TypeId, String)>,
    times: HashMap<String, usize>,
    /// The keys of the author, and all calls inside of steps that are kept.
    used: HashSet<String>,
    questions: HashSet<String>,
}

/// What a step did inside. It does not run again when its result is kept, so nobody else can get these results and answers.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Inside {
    pub(super) steps: Vec<String>,
    pub(super) questions: Vec<String>,
}

type Call = (String, String, Option<usize>);

impl Calls {
    /// Starts with the results of an earlier run.
    pub(super) fn after(steps: &BTreeMap<String, Kept>) -> Self {
        let mut calls = Self::default();
        for (key, step) in steps {
            calls.used.extend(step.inside.steps.iter().cloned());
            let questions = step.inside.questions.iter();
            calls.questions.extend(questions.cloned());
            let Some(Parts {
                kind,
                name,
                version,
                times,
            }) = decode(key)
            else {
                continue;
            };
            let versions = calls.kept.entry((kind, name, times)).or_default();
            versions.push(version);
        }
        calls
    }

    /// Refuses to run a step again when its result is there, but from another version of the step.
    pub(super) fn check_version(&self, key: &str) -> Result<()> {
        let Some(own) = decode(key) else {
            return Ok(());
        };
        let call = (own.kind, own.name, own.times);
        let versions = self.kept.get(&call).map_or(&[][..], Vec::as_slice);
        if versions.iter().all(|version| *version == own.version) {
            return Ok(());
        }
        Err(invalid(format!(
            "Checkpoint cache for step '{}' was created by a different step definition. Start a new run or restore a checkpoint \
             created by the current workflow version.",
            call.1
        )))
    }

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
        loop {
            let key = encode(&parts, Some(*times));
            *times += 1;
            if !self.used.contains(&key) {
                return Ok(key);
            }
        }
    }

    /// Remembers a question of this run. Each one needs an id of its own, or the answer to one would count for another one.
    pub(super) fn ask(&mut self, id: &str) -> Result<()> {
        if self.questions.insert(id.to_owned()) {
            return Ok(());
        }
        Err(invalid(format!(
            "The function asked another question with the ID '{id}'. Each question needs an ID of its own."
        )))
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

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}
