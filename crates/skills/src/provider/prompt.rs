//! The list of skills in the instructions.

use std::sync::Arc;

use agent_framework_core::types::Result;

use crate::Skill;
use crate::frontmatter::invalid;
use crate::text::escape;

const START: &str = "\
You have access to skills containing domain-specific knowledge and capabilities.
Each skill provides specialized instructions, reference documents, and assets for specific tasks.

<available_skills>
";

const STEPS: &str = "
</available_skills>

When a task aligns with a skill's domain, follow these steps in exact order:
- Use `load_skill` to retrieve the skill's instructions.
- Follow the provided guidance.
";

const END: &str = "
Only load what is needed, when it is needed.";

const RESOURCE_HINT: &str = r#"- Use `read_skill_resource` to read any referenced resources, using the name exactly as listed
   (e.g. `"style-guide"` not `"style-guide.md"`, `"references/FAQ.md"` not `"FAQ.md"`).
"#;

const SCRIPT_HINT: &str = r#"- Use `run_skill_script` to run referenced scripts, using the name exactly as listed.
- Pass named script arguments inside `args` as a JSON object, including for inline scripts (e.g. `args: {"length": 24}`), not as top-level tool parameters.
- For file-based scripts that document CLI-style positional arguments, pass `args` as an array of strings (e.g. `args: ["input.docx", "--output", "result.idx"]`).
"#;

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    Skills,
    ResourceHint,
    ScriptHint,
}

/// The text around the list of skills.
#[derive(Debug, Clone)]
pub(super) struct PromptTemplate(Vec<Part>);

impl Default for PromptTemplate {
    fn default() -> Self {
        let text = |text: &str| Part::Text(text.to_owned());
        Self(vec![
            text(START),
            Part::Skills,
            text(STEPS),
            Part::ResourceHint,
            text("\n"),
            Part::ScriptHint,
            text(END),
        ])
    }
}

impl PromptTemplate {
    /// Reads a template: `{skills}`, `{resource_instructions}` and `{runner_instructions}` are places, `{{` and `}}` are braces.
    pub(super) fn parse(template: &str) -> Result<Self> {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut rest = template;
        while let Some(position) = rest.find(['{', '}']) {
            let (before, after) = rest.split_at(position);
            text.push_str(before);
            if let Some((brace, after)) = double_brace(after) {
                text.push(brace);
                rest = after;
                continue;
            }
            let (part, after) = place(after).ok_or_else(|| {
                invalid(
                    "The provided instruction_template is not a valid format string. It must contain a '{skills}' placeholder and \
                     escape any literal '{' or '}' by doubling them ('{{' or '}}').",
                )
            })?;
            parts.push(Part::Text(std::mem::take(&mut text)));
            parts.push(part);
            rest = after;
        }
        text.push_str(rest);
        parts.push(Part::Text(text));
        if !parts.contains(&Part::Skills) {
            return Err(invalid(
                "The provided instruction_template must contain a '{skills}' placeholder.",
            ));
        }
        Ok(Self(parts))
    }

    /// Fills the template. The texts of the skills are put in one time, so braces in a description stay as they are.
    pub(super) fn fill(&self, skills: &[Arc<dyn Skill>], has_scripts: bool) -> String {
        let parts = self.0.iter().map(|part| match part {
            Part::Text(text) => text.clone(),
            Part::Skills => list(skills),
            Part::ResourceHint => RESOURCE_HINT.to_owned(),
            Part::ScriptHint if has_scripts => SCRIPT_HINT.to_owned(),
            Part::ScriptHint => String::new(),
        });
        parts.collect()
    }
}

fn double_brace(text: &str) -> Option<(char, &str)> {
    let open = text.strip_prefix("{{").map(|rest| ('{', rest));
    open.or_else(|| text.strip_prefix("}}").map(|rest| ('}', rest)))
}

fn place(text: &str) -> Option<(Part, &str)> {
    let (name, rest) = text.strip_prefix('{')?.split_once('}')?;
    let part = match name {
        "skills" => Part::Skills,
        "resource_instructions" => Part::ResourceHint,
        "runner_instructions" => Part::ScriptHint,
        _ => return None,
    };
    Some((part, rest))
}

/// The skills, sorted by name. The same skills give the same text, so the prompt cache of the service works.
fn list(skills: &[Arc<dyn Skill>]) -> String {
    let mut known: Vec<_> = skills.iter().map(Skill::frontmatter).collect();
    known.sort_by_key(|frontmatter| frontmatter.name());
    let elements = known.into_iter().map(|frontmatter| {
        let name = escape(frontmatter.name());
        let description = escape(frontmatter.description());
        format!(
            "  <skill>\n    <name>{name}</name>\n    <description>{description}</description>\n  </skill>"
        )
    });
    elements.collect::<Vec<_>>().join("\n")
}
