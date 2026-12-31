//! What the program says about a tool.

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use serde::Deserialize;
use serde_json::Value;

use crate::{Confidentiality, Integrity, PRINCIPALS, Principals};

pub(crate) const SOURCE_INTEGRITY: &str = "source_integrity";
pub(crate) const CONFIDENTIALITY: &str = "confidentiality";
pub(crate) const MAX_CONFIDENTIALITY: &str = "max_allowed_confidentiality";
pub(crate) const ACCEPTS_UNTRUSTED: &str = "accepts_untrusted";
pub(crate) const GUIDANCE: &str = "standing_guidance";

const KEYS: [&str; 4] = [
    ACCEPTS_UNTRUSTED,
    CONFIDENTIALITY,
    MAX_CONFIDENTIALITY,
    SOURCE_INTEGRITY,
];

/// A key that is so near to a real one is a mistake. It is the limit of the Python version.
const NEAR: f64 = 0.9;

/// The persons that a policy names.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Persons {
    Absent,
    Invalid,
    Valid(Principals),
}

/// The policy in the properties of a tool.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct ToolPolicy {
    /// Who can have written the results. `None`: nobody said it.
    pub(crate) source_integrity: Option<Integrity>,
    /// Who may read the results.
    pub(crate) confidentiality: Confidentiality,
    /// The most confidential data that may go to the tool. `None` is no limit.
    pub(crate) limit: Option<Confidentiality>,
    /// The tool may run on the word of a stranger.
    pub(crate) accepts_untrusted: bool,
    /// The persons of the source and of the destination.
    pub(crate) persons: Persons,
    /// Texts of the program that go behind each result.
    pub(crate) guidance: Vec<String>,
    /// Why the policy cannot be used. A tool with such a policy never runs.
    pub(crate) errors: Vec<String>,
}

impl ToolPolicy {
    pub(crate) fn of(tool: &Tool, default_confidentiality: Confidentiality) -> Self {
        let properties = &tool.spec().additional_properties;
        let mut errors: Vec<String> = properties.keys().filter_map(|key| mistake(key)).collect();
        let source_integrity = read(properties, SOURCE_INTEGRITY, &mut errors);
        let confidentiality = read(properties, CONFIDENTIALITY, &mut errors);
        let limit = read(properties, MAX_CONFIDENTIALITY, &mut errors);
        let accepts_untrusted = match properties.get(ACCEPTS_UNTRUSTED) {
            None => false,
            Some(Value::Bool(accepts)) => *accepts,
            Some(_) => {
                errors.push(format!("{ACCEPTS_UNTRUSTED} must be a boolean"));
                false
            }
        };
        let persons = match properties.get(PRINCIPALS).map(Principals::read) {
            None => Persons::Absent,
            Some(Err(_)) => Persons::Invalid,
            Some(Ok(principals)) => Persons::Valid(principals),
        };
        Self {
            source_integrity,
            confidentiality: confidentiality.unwrap_or(default_confidentiality),
            limit,
            accepts_untrusted,
            persons,
            guidance: guidance(properties, tool.name()),
            errors,
        }
    }

    /// The persons that may get the results. `None`: the results are not for certain persons, or nobody named them.
    pub(crate) fn readers(&self, tool: &str) -> Option<&Principals> {
        if self.confidentiality != Confidentiality::UserIdentity {
            return None;
        }
        if let Persons::Valid(principals) = &self.persons {
            return Some(principals);
        }
        tracing::warn!(
            tool,
            "The tool gives data of persons and does not name them. Nobody may get this data."
        );
        None
    }
}

fn read<T: for<'a> Deserialize<'a>>(
    properties: &JsonMap,
    key: &str,
    errors: &mut Vec<String>,
) -> Option<T> {
    let value = properties.get(key)?;
    let parsed = T::deserialize(value).ok();
    if parsed.is_none() {
        errors.push(match value {
            Value::String(name) => format!("{key} has unknown value '{name}'"),
            _ => format!("{key} must be a string"),
        });
    }
    parsed
}

fn guidance(properties: &JsonMap, tool: &str) -> Vec<String> {
    let entries = match properties.get(GUIDANCE) {
        None | Some(Value::Null) => return Vec::new(),
        Some(Value::Array(entries)) => entries.as_slice(),
        Some(_) => {
            tracing::warn!(tool, "Ignored a standing_guidance that is not a list.");
            return Vec::new();
        }
    };
    let texts = entries.iter().filter_map(|entry| {
        let text = entry.as_str().filter(|text| !text.is_empty());
        if text.is_none() {
            tracing::warn!(
                tool,
                "Ignored an entry of standing_guidance that is not a text."
            );
        }
        text.map(str::to_owned)
    });
    texts.collect()
}

/// Says which key the program wanted, when a key is almost one.
fn mistake(key: &str) -> Option<String> {
    if KEYS.contains(&key) {
        return None;
    }
    let letters: Vec<char> = key.to_lowercase().chars().collect();
    let near = KEYS.iter().map(|known| {
        let known_letters: Vec<char> = known.chars().collect();
        (similarity(&letters, &known_letters), known)
    });
    let (value, known) = near.max_by(|(one, _), (other, _)| one.total_cmp(other))?;
    (value >= NEAR).then(|| format!("unknown FIDES policy key '{key}'; did you mean '{known}'?"))
}

/// The measure of `difflib` in Python: two times the letters in common blocks, for all letters.
fn similarity(one: &[char], other: &[char]) -> f64 {
    let count = |number: usize| f64::from(u32::try_from(number).unwrap_or(u32::MAX));
    let all = count(one.len() + other.len());
    // A long key cannot be near, so nobody pays for it.
    if 2.0 * count(one.len().min(other.len())) < NEAR * all {
        return 0.0;
    }
    2.0 * count(common(one, other)) / all
}

fn common(one: &[char], other: &[char]) -> usize {
    let mut best = (0, 0, 0);
    // The lengths of the common blocks that end at the letter before.
    let mut before = vec![0; other.len() + 1];
    for (row, letter) in one.iter().enumerate() {
        let mut now = vec![0; other.len() + 1];
        let cells = now.iter_mut().skip(1).zip(&before).zip(other).enumerate();
        for (column, ((cell, before), other)) in cells {
            if letter == other {
                *cell = before + 1;
                if *cell > best.0 {
                    best = (*cell, row + 1 - *cell, column + 1 - *cell);
                }
            }
        }
        before = now;
    }
    let (length, at_one, at_other) = best;
    if length == 0 {
        return 0;
    }
    let (left, rest) = one.split_at(at_one);
    let (other_left, other_rest) = other.split_at(at_other);
    let right = rest.get(length..).unwrap_or_default();
    let other_right = other_rest.get(length..).unwrap_or_default();
    length + common(left, other_left) + common(right, other_right)
}
