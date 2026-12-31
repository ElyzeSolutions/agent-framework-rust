//! The text of a loaded skill.

use std::borrow::Cow;
use std::fmt::Write;
use std::sync::Arc;

use agent_framework_core::types::{Letters, spaced_json};

use crate::{SkillFrontmatter, SkillMembers, SkillResource, SkillScript};

/// The text that a model gets when it loads a skill.
///
/// The names and the descriptions are escaped, the instructions are not. A skill without resources or scripts says so, so that the
/// model does not invent a name.
#[must_use]
pub fn skill_text(
    frontmatter: &SkillFrontmatter,
    instructions: &str,
    members: &SkillMembers,
) -> String {
    format!(
        "<name>{}</name>\n<description>{}</description>\n\n<instructions>\n{instructions}\n</instructions>\n\n{}",
        escape(frontmatter.name()),
        escape(frontmatter.description()),
        members_text(members),
    )
}

/// The two lists at the end of the text.
pub(crate) fn members_text(members: &SkillMembers) -> String {
    let resources = members.resources().iter().map(resource_element);
    let scripts = members.scripts().iter().map(script_element);
    let resources = list("available_resources", &resources.collect::<Vec<_>>());
    let scripts = list("available_scripts", &scripts.collect::<Vec<_>>());
    format!("{resources}\n\n{scripts}")
}

fn list(tag: &str, elements: &[String]) -> String {
    if elements.is_empty() {
        return format!("<{tag} />");
    }
    format!("<{tag}>\n{}\n</{tag}>", elements.join("\n"))
}

fn resource_element(resource: &Arc<dyn SkillResource>) -> String {
    let attributes = attributes(resource.name(), resource.description());
    format!("  <resource {attributes}/>")
}

fn script_element(script: &Arc<dyn SkillScript>) -> String {
    let attributes = attributes(script.name(), script.description());
    let Some(schema) = script.parameters_schema() else {
        return format!("  <script {attributes}/>");
    };
    let schema = spaced_json(schema, Letters::Ascii, true);
    let schema = escape_text(&schema);
    format!(
        "  <script {attributes}>\n    <parameters_schema>{schema}</parameters_schema>\n  </script>"
    )
}

fn attributes(name: &str, description: Option<&str>) -> String {
    let mut text = format!("name=\"{}\"", escape(name));
    if let Some(description) = description.filter(|text| !text.is_empty()) {
        // Writing into a text cannot fail.
        let _ = write!(text, " description=\"{}\"", escape(description));
    }
    text
}

/// Escapes a text for an attribute.
pub(crate) fn escape(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>', '"', '\'']) {
        return Cow::Borrowed(text);
    }
    let text = escape_text(text);
    Cow::Owned(text.replace('"', "&quot;").replace('\'', "&#x27;"))
}

/// Escapes a text between two tags. Quotes stay, so JSON stays easy to read.
fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
