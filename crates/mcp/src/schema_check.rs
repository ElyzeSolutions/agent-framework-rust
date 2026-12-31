//! Checks a value against a schema that a server gave.
//!
//! The schema is from a stranger, and often the value too. So a small one may not take all time or memory of the program: the check
//! opens no address and no file, runs on a thread of its own with much room, and leaves out a schema with too many references.

use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use jsonschema::paths::{Location, LocationSegment};
use jsonschema::{PatternOptions, Validator};
use serde_json::Value;

/// The memory for the recursion of one check. The system gives only what the check uses.
const STACK: usize = 64 << 20;

/// The most references of a schema. They can form a chain, and each step of it is one step deeper.
const MAX_REFERENCES: usize = 1000;

/// The most references of a schema, times the depth of the value: a chain can start again on each level.
const MAX_STEPS: usize = 10_000;

/// The most steps back of one pattern on one text.
const MAX_BACKTRACKS: usize = 100_000;

/// Why a value is not right.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Mismatch {
    /// The schema itself is wrong, or names another document.
    #[error("{0}")]
    Schema(String),
    /// The place and the rule, and not the value: it can be private.
    #[error("at {place} (failed '{rule}')")]
    Value { place: String, rule: String },
    #[error("the check broke")]
    Broken,
}

/// A schema that is compiled at its first use. The copies share it.
#[derive(Debug, Clone, Default)]
pub(crate) struct SchemaCheck(Arc<OnceLock<Result<Compiled, String>>>);

/// It comes from a schema that stands beside it, and says nothing more.
impl PartialEq for SchemaCheck {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug)]
struct Compiled {
    /// `None`: the schema has too many references.
    validator: Option<Validator>,
    references: usize,
}

impl SchemaCheck {
    /// Checks a value. `schema` is the one that this value belongs to.
    pub(crate) async fn check(&self, schema: &Value, value: Value) -> Result<(), Mismatch> {
        let (own, schema) = (self.clone(), schema.clone());
        // The outer thread only waits. So a check that takes long stops no other work of the program.
        let work = tokio::task::spawn_blocking(move || {
            let check = move || own.problem(&schema, &value);
            let thread = std::thread::Builder::new().stack_size(STACK);
            let thread = thread.spawn(check).map_err(|_| Mismatch::Broken)?;
            thread.join().unwrap_or(Err(Mismatch::Broken))
        });
        work.await.unwrap_or(Err(Mismatch::Broken))
    }

    fn problem(&self, schema: &Value, value: &Value) -> Result<(), Mismatch> {
        let compiled = self.0.get_or_init(|| compile(schema)).as_ref();
        let compiled = compiled.map_err(|error| Mismatch::Schema(error.clone()))?;
        let is_small = compiled.references.saturating_mul(depth(value)) <= MAX_STEPS;
        let Some(validator) = compiled.validator.as_ref().filter(|_| is_small) else {
            tracing::warn!("a schema of an MCP server is too complex, so its value is not checked");
            return Ok(());
        };
        // The mistake nearest to the root explains the most.
        let errors = validator.iter_errors(value);
        let first = errors.min_by_key(|error| error.instance_path().segments().count());
        first.map_or(Ok(()), |error| {
            Err(Mismatch::Value {
                place: path(error.instance_path()),
                rule: error.kind().keyword().to_owned(),
            })
        })
    }
}

fn compile(schema: &Value) -> Result<Compiled, String> {
    let references = references(schema);
    if references > MAX_REFERENCES {
        return Ok(Compiled {
            validator: None,
            references,
        });
    }
    let patterns = PatternOptions::fancy_regex().backtrack_limit(MAX_BACKTRACKS);
    let options = jsonschema::options()
        .offline()
        .with_pattern_options(patterns);
    let validator = options.build(schema).map_err(|error| error.to_string())?;
    Ok(Compiled {
        validator: Some(validator),
        references,
    })
}

/// How many references the schema has. The JSON of a server is at most 128 levels deep, because the parser stops there.
fn references(schema: &Value) -> usize {
    match schema {
        Value::Array(parts) => parts.iter().map(references).sum(),
        Value::Object(parts) => parts
            .iter()
            .map(|(key, part)| {
                let is_one = matches!(&**key, "$ref" | "$dynamicRef" | "$recursiveRef");
                usize::from(is_one) + references(part)
            })
            .sum(),
        _ => 0,
    }
}

fn depth(value: &Value) -> usize {
    1 + match value {
        Value::Array(parts) => parts.iter().map(depth).max().unwrap_or(0),
        Value::Object(parts) => parts.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

fn path(place: &Location) -> String {
    let mut text = String::from("$");
    for step in place.segments() {
        // A `String` takes each text.
        let _ = match step {
            LocationSegment::Property(name) => write!(text, ".{name}"),
            LocationSegment::Index(index) => write!(text, "[{index}]"),
        };
    }
    text
}
