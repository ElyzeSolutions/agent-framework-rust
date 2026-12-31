//! The instructions for the model that designs a surface.
//!
//! The two default texts come from the A2UI toolkit of the AG-UI project, see the file `NOTICE`.

use agent_framework_core::types::{Letters, spaced_json};
use serde_json::Value;

use super::A2uiProblem;
use super::surface::Surface;

const GENERATION: &str = include_str!("prompts/generation.txt");
const DESIGN: &str = include_str!("prompts/design.txt");

/// The rules for the model that designs surfaces.
///
/// Without a text of its own, a part has its default. An empty text removes the part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct A2uiGuidelines {
    /// How to write the JSON of a surface.
    pub generation: Option<String>,
    /// How a good surface looks.
    pub design: Option<String>,
    /// More rules, for example how to put the components of your catalog together. It has no default.
    pub composition: Option<String>,
}

/// A surface that the model must change.
pub(super) struct Edit<'a> {
    pub(super) id: &'a str,
    pub(super) surface: &'a Surface,
    pub(super) changes: Option<&'a str>,
}

/// The whole prompt: rules, components of the client, and the surface to change.
pub(super) fn write(
    guidelines: &A2uiGuidelines,
    context: String,
    edit: Option<&Edit<'_>>,
) -> String {
    let generation = guidelines.generation.as_deref().unwrap_or(GENERATION);
    let design = guidelines.design.as_deref().unwrap_or(DESIGN);
    let composition = guidelines.composition.clone().unwrap_or_default();
    let design = if design.is_empty() {
        String::new()
    } else {
        format!("## Design Guidelines\n{design}")
    };
    let edit = edit.map_or_else(String::new, write_edit);
    let mut parts = vec![generation.to_owned(), design, context, composition, edit];
    parts.retain(|part| !part.is_empty());
    parts.join("\n")
}

fn write_edit(edit: &Edit<'_>) -> String {
    let components = Value::Array(edit.surface.components.clone());
    let mut text = format!(
        "## Editing an existing surface\n\
         You are editing surface '{}'. Produce the FULL updated components array and data model — not just a diff. \
         Preserve component ids that the user has not asked to change so the renderer can reconcile them. \
         Reuse the same catalogId.\n\n\
         ### Previous components\n{}\n\n\
         ### Previous data\n{}\n",
        edit.id,
        pretty(&components),
        pretty(&edit.surface.data),
    );
    if let Some(changes) = edit.changes.filter(|changes| !changes.is_empty()) {
        text.push_str("\n### Requested changes\n");
        text.push_str(changes);
        text.push('\n');
    }
    text
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value)
        .unwrap_or_else(|_| spaced_json(value, Letters::Unicode, false))
}

/// Adds the mistakes of the last try.
pub(super) fn with_problems(prompt: &str, problems: &[A2uiProblem]) -> String {
    if problems.is_empty() {
        return prompt.to_owned();
    }
    let lines: Vec<String> = problems
        .iter()
        .map(|it| format!("- [{}] {}: {}", it.code, it.path, it.message))
        .collect();
    let lines = lines.join("\n");
    format!("{prompt}\n\n## Previous attempt was invalid — fix these and regenerate:\n{lines}\n")
}
