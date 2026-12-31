//! Labels that somebody outside of the framework wrote. They can only make a label stricter.

use agent_framework_core::types::JsonMap;
use serde::Deserialize;
use serde_json::Value;

use crate::{Confidentiality, Integrity, Label, combine};

/// The key of a label on a content and in the arguments of a call.
pub(crate) const SECURITY_LABEL: &str = "security_label";
/// The old name of [`SECURITY_LABEL`].
pub(crate) const OLD_LABEL: &str = "label";

/// Reads a claim that has both parts. Its notes and its persons never count: only the program may name persons.
pub(crate) fn complete(claim: &Value) -> Option<Label> {
    let part = |name| claim.get(name);
    Some(Label::new(
        Integrity::deserialize(part("integrity")?).ok()?,
        Confidentiality::deserialize(part("confidentiality")?).ok()?,
    ))
}

/// Joins a claim on a result into the label that the result has without it.
///
/// A claim says that somebody knows something about the content. What cannot be read in it could be a warning, so it counts as one: an
/// integrity that is missing or unknown is untrusted, and an unknown confidentiality is for nobody.
pub(crate) fn restrict(label: &Label, claim: &Value) -> Label {
    if claim.is_null() {
        return label.clone();
    }
    let integrity = claim.get("integrity").map(Integrity::deserialize);
    let integrity = integrity
        .and_then(Result::ok)
        .unwrap_or(Integrity::Untrusted);
    let confidentiality = match claim.get("confidentiality") {
        Some(value) => Confidentiality::deserialize(value).unwrap_or(Confidentiality::UserIdentity),
        None if claim.is_object() => Confidentiality::Public,
        None => Confidentiality::UserIdentity,
    };
    let mut joined = combine([label, &Label::new(integrity, confidentiality)]);
    // The claim names nobody. When the program named the persons of this content, they stay.
    if label.confidentiality == Confidentiality::UserIdentity
        && let Some(principals) = label.principals()
    {
        joined = joined.only_for(&principals);
    }
    joined
}

/// Reads a claim on a message that comes back. The session wrote it, or a stranger, and nobody can see who. So it makes a label only
/// stricter, but its persons count: they say who may read the content.
pub(crate) fn stored(claim: &Value) -> Label {
    let label = Label::deserialize(claim).unwrap_or_else(|_| restrict(&Label::default(), claim));
    label.only_facts()
}

/// All complete claims at any depth of the arguments of a call.
pub(crate) fn in_arguments(arguments: &JsonMap) -> Vec<Label> {
    let mut found = Vec::new();
    let mut open: Vec<&Value> = Vec::new();
    look(arguments, &mut found, &mut open);
    while let Some(value) = open.pop() {
        match value {
            Value::Object(map) => look(map, &mut found, &mut open),
            Value::Array(items) => open.extend(items),
            _ => {}
        }
    }
    found
}

fn look<'a>(map: &'a JsonMap, found: &mut Vec<Label>, open: &mut Vec<&'a Value>) {
    let claim = map.get(SECURITY_LABEL).or_else(|| map.get(OLD_LABEL));
    found.extend(claim.and_then(complete));
    open.extend(map.values());
}
