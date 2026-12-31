//! Checks the structured result of a tool against the schema that its server gave.
//!
//! The schema and the result are both from the server, so a small one may not take all time or memory of the program: the check opens no
//! address and no file, runs on a thread of its own with much room, and leaves out a schema with too many references.

use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use agent_framework_core::types::JsonMap;
use jsonschema::paths::{Location, LocationSegment};
use jsonschema::{PatternOptions, Validator};
use serde_json::Value;

use crate::McpError;

/// The memory for the recursion of one check. The system gives only what the check uses.
const STACK: usize = 64 << 20;

/// The most references of a schema. They can form a chain, and each step of it is one step deeper.
const MAX_REFERENCES: usize = 1000;

/// The most references of a schema, times the depth of the result: a chain can start again on each level.
const MAX_STEPS: usize = 10_000;

/// The most steps back of one pattern on one text.
const MAX_BACKTRACKS: usize = 100_000;

/// The schema of the results of a tool. It is compiled at its first use, and the copies of a tool share it.
#[derive(Debug, Clone, Default)]
pub(crate) struct OutputSchema(Arc<OnceLock<Result<Compiled, String>>>);

/// It comes from the definition of the tool, and says nothing more.
impl PartialEq for OutputSchema {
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

impl OutputSchema {
    /// Checks the result of a call that worked. `definition` is the one that this value belongs to.
    pub(crate) async fn check(
        &self,
        tool: &str,
        definition: &JsonMap,
        result: &JsonMap,
    ) -> Result<(), McpError> {
        let Some(schema) = definition.get("outputSchema").filter(|it| !it.is_null()) else {
            return Ok(());
        };
        let (own, tool, schema) = (self.clone(), tool.to_owned(), schema.clone());
        let structured = result.get("structuredContent").cloned();
        // The outer thread only waits. So a check that takes long stops no other work of the program.
        let work = tokio::task::spawn_blocking(move || {
            let check = move || own.problem(&tool, &schema, structured.as_ref());
            let thread = std::thread::Builder::new().stack_size(STACK);
            let thread = thread.spawn(check).map_err(|error| error.to_string())?;
            let broken = |_| Err("The check of the structured result broke".to_owned());
            thread.join().unwrap_or_else(broken)
        });
        let problem = work.await.unwrap_or_else(|error| Err(error.to_string()));
        problem.map_err(McpError::Other)
    }

    fn problem(
        &self,
        tool: &str,
        schema: &Value,
        structured: Option<&Value>,
    ) -> Result<(), String> {
        let compiled = self.0.get_or_init(|| compile(schema)).as_ref();
        let compiled =
            compiled.map_err(|error| format!("Invalid schema for tool {tool}: {error}"))?;
        // `null` is a result, and nothing is none.
        let Some(result) = structured else {
            return Err(format!(
                "Tool {tool} has an output schema but did not return structured content"
            ));
        };
        let is_small = compiled.references.saturating_mul(depth(result)) <= MAX_STEPS;
        let Some(validator) = compiled.validator.as_ref().filter(|_| is_small) else {
            tracing::warn!(
                tool,
                "the output schema of the MCP tool is too complex, so its result is not checked"
            );
            return Ok(());
        };
        // The mistake nearest to the root explains the most.
        let errors = validator.iter_errors(result);
        let first = errors.min_by_key(|error| error.instance_path().segments().count());
        let Some(error) = first else { return Ok(()) };
        // The place and the rule, and not the value: it can be private.
        let place = path(error.instance_path());
        let rule = error.kind().keyword();
        Err(format!(
            "Invalid structured content returned by tool {tool} at {place} (failed '{rule}')"
        ))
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
