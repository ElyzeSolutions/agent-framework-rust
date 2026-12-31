//! The tools that the model saw in a run.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_types::{JsonMap, TOOL_DEFINITIONS};
use serde_json::{Value, json};

use super::{Tool, ToolRunner};

/// Collects the tools of each model call of one run, for the evaluation of its answer.
///
/// The agent makes one for a run, calls [`record`](Self::record) with the tools of each request, and at the end
/// [`write_to`](Self::write_to) with the properties of its answer.
#[derive(Debug, Clone, Default)]
pub struct ExposedTools(BTreeMap<String, Exposed>);

/// Asks a run to write the tools that the model saw into its answer. Put it into the values of the run:
/// `agent.run("Hi").value(RecordTools)`.
///
/// Only the run that gets it writes them. The agents that its tools start do not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecordTools;

#[derive(Debug, Clone)]
struct Exposed {
    description: String,
    schema: Arc<Value>,
    is_changed: bool,
}

impl ExposedTools {
    /// Adds the tools of one model call. For a known name the later definition stays, with a mark when the schema is another one.
    /// Tools of the service are left out: they have no schema.
    pub fn record(&mut self, tools: &[Tool]) {
        for tool in tools {
            let spec = tool.spec();
            if matches!(tool.runner(), ToolRunner::Service(_)) {
                continue;
            }
            let Some(known) = self.0.get_mut(&spec.name) else {
                let exposed = Exposed {
                    description: spec.description.clone(),
                    schema: Arc::clone(&spec.parameters),
                    is_changed: false,
                };
                self.0.insert(spec.name.clone(), exposed);
                continue;
            };
            // Most calls of a run have the same tools, so the pointers are equal and nobody compares the schemas.
            if !Arc::ptr_eq(&known.schema, &spec.parameters) {
                known.is_changed |= known.schema != spec.parameters;
                known.schema = Arc::clone(&spec.parameters);
            }
            if known.description != spec.description {
                known.description.clone_from(&spec.description);
            }
        }
    }

    /// Writes the definitions under [`TOOL_DEFINITIONS`]. A run without tools writes an empty object: this says that the model saw no
    /// tool, and a missing key says that nobody knows.
    pub fn write_to(&self, properties: &mut JsonMap) {
        let definitions = self.0.iter().map(|(name, tool)| {
            let mut definition = json!({
                "description": tool.description,
                "input_schema": *tool.schema,
            });
            if tool.is_changed
                && let Some(definition) = definition.as_object_mut()
            {
                definition.insert("schema_changed".to_owned(), true.into());
            }
            (name.clone(), definition)
        });
        let definitions: JsonMap = definitions.collect();
        properties.insert(TOOL_DEFINITIONS.to_owned(), definitions.into());
    }
}
