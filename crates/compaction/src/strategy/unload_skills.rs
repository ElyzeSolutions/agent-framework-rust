//! Hides the text of skills that the model does not need any more.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, JsonMap, Message, Result};
use agent_framework_core::{ArgumentError, Tool};
use serde_json::{Value, json};

use super::{Pins, SharedTokenizer, group_strategy, require};
use crate::groups::{GroupRef, Groups};
use crate::links::call_type;
use crate::pairs::{ContentPlace, call_result_pairs, completed_calls, content_at, is_success};
use crate::reason;

/// The names of the skills to unload, on the result of the tool. No name means all skills.
pub const SKILL_UNLOAD_SELECTION_KEY: &str = "_skill_unload_selection";
/// The name of the skill, on a result that has text of a skill. The skills write it.
pub const SKILL_CONTEXT_NAME_KEY: &str = "_skill_context_name";
/// The tools that load text of a skill.
const LOADERS: [&str; 2] = ["load_skill", "read_skill_resource"];

/// Hides the instructions and files of skills that the model names with the tool `unload_skill`.
///
/// Use it inside of [`AgentTriggeredCompactionStrategy`](super::AgentTriggeredCompactionStrategy), which gives the tool to the agent.
/// The names come from the results of the tools, not from the arguments of the model.
#[derive(Clone)]
pub struct UnloadSkillsCompactionStrategy {
    tool_name: String,
    needs_approval: bool,
    pins: Pins,
    tokenizer: Option<SharedTokenizer>,
}

group_strategy!(UnloadSkillsCompactionStrategy, {
    fn trigger_tool(&self) -> Option<Tool> {
        Some(self.unload_tool())
    }
});

impl Default for UnloadSkillsCompactionStrategy {
    fn default() -> Self {
        Self {
            tool_name: "unload_skill".to_owned(),
            needs_approval: false,
            pins: Pins::default(),
            tokenizer: None,
        }
    }
}

/// Which skills go.
enum Selection {
    All,
    Named(HashSet<String>),
}

impl UnloadSkillsCompactionStrategy {
    fn counter(&self) -> Option<SharedTokenizer> {
        self.tokenizer.clone()
    }

    /// Unloads with the tool `unload_skill`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the name of the tool.
    ///
    /// # Errors
    ///
    /// The name is empty.
    pub fn with_tool_name(mut self, name: impl Into<String>) -> Result<Self> {
        let name = name.into();
        require(!name.trim().is_empty(), "tool_name must not be empty.")?;
        self.tool_name = name;
        Ok(self)
    }

    /// A person must agree before the tool runs.
    #[must_use]
    pub fn needs_approval(mut self) -> Self {
        self.needs_approval = true;
        self
    }

    fn unload_tool(&self) -> Tool {
        let description = "Unloads the full instructions and resources for one or more loaded skills. Omit skill_name to unload \
                           all loaded skills. Call this tool by itself after the relevant skill work is complete; do not call it \
                           in parallel with other tools.";
        let schema = json!({
            "type": "object",
            "properties": {
                "skill_name": {
                    "oneOf": [
                        {"type": "string"},
                        {"type": "array", "items": {"type": "string"}},
                    ],
                    "description": "The name of a skill to unload, a list of skill names to unload, or omit to unload all loaded \
                                    skills.",
                },
            },
            "additionalProperties": false,
        });
        let tool = Tool::with_schema(
            self.tool_name.clone(),
            description,
            schema,
            |arguments: JsonMap, _| async move { select(arguments.get("skill_name")) },
        );
        if self.needs_approval {
            tool.needs_approval()
        } else {
            tool
        }
    }

    fn decide(&self, groups: &mut Groups<'_>) {
        let Some(selection) = self.selection(groups) else {
            return;
        };
        let unloaded: Vec<_> = groups
            .visible()
            .filter(|group| match (skills_of(group), &selection) {
                (None, _) => false,
                (Some(_), Selection::All) => true,
                (Some(skills), Selection::Named(names)) => skills.is_subset(names),
            })
            .filter(|group| !self.pins.hold(group))
            .map(|group| group.index())
            .collect();
        for index in unloaded {
            groups.exclude(index, reason::SKILL_UNLOAD);
        }
    }

    /// What the newest group asks for. A request in a wrong form asks for nothing.
    fn selection(&self, groups: &Groups<'_>) -> Option<Selection> {
        let newest = groups.newest()?;
        let messages: Vec<&Message> = newest.messages().collect();
        let mut names = HashSet::new();
        for pair in completed_calls(&messages, &self.tool_name) {
            let result = content_at(&messages, pair.result)?.as_function_result()?;
            let items = result.items.as_deref().unwrap_or_default().iter();
            let mut selections = items
                .filter(|item| item.as_text().is_some())
                .filter_map(|item| item.additional_properties.get(SKILL_UNLOAD_SELECTION_KEY));
            let (selection, None) = (selections.next()?.as_array()?, selections.next()) else {
                return None;
            };
            let selected: Option<Vec<_>> = selection
                .iter()
                .map(|name| name.as_str().map(same_name))
                .collect();
            let selected: Vec<_> = selected?
                .into_iter()
                .filter(|name| !name.is_empty())
                .collect();
            if selected.is_empty() {
                return Some(Selection::All);
            }
            names.extend(selected);
        }
        (!names.is_empty()).then_some(Selection::Named(names))
    }
}

/// The answer of the tool: a text for the model, and the names for the strategy.
fn select(argument: Option<&Value>) -> Result<Content, ArgumentError> {
    let invalid =
        |rule: &str| ArgumentError::new("skill_name", rule, format!("skill_name {rule}."));
    let names = match argument {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(name)) => vec![name.as_str()],
        Some(Value::Array(names)) => {
            let names: Option<Vec<_>> = names.iter().map(Value::as_str).collect();
            names.ok_or_else(|| invalid("must contain only strings"))?
        }
        Some(_) => return Err(invalid("must be a string, a sequence of strings, or None")),
    };
    let names: Vec<_> = names
        .into_iter()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    let text = if names.is_empty() {
        "All loaded skills will be unloaded before the next model call.".to_owned()
    } else {
        let quoted: Vec<_> = names.iter().map(|name| format!("'{name}'")).collect();
        format!(
            "Skill(s) {} will be unloaded before the next model call.",
            quoted.join(", ")
        )
    };
    Ok(Content::text(text).with_property(SKILL_UNLOAD_SELECTION_KEY, names))
}

/// The skills of a group that has nothing but text of skills. Each call must have a good result that names its skill.
fn skills_of(group: &GroupRef<'_>) -> Option<HashSet<String>> {
    let visible = group.entries().filter(|entry| !entry.is_excluded());
    let messages: Vec<&Message> = visible.map(|entry| entry.message.as_ref()).collect();
    let pairs = call_result_pairs(&messages).into_iter();
    let results: HashMap<_, _> = pairs.map(|pair| (pair.call, pair.result)).collect();
    let mut skills = HashSet::new();
    for (message, contents) in messages.iter().enumerate() {
        for (content, call) in contents.contents.iter().enumerate() {
            if call_type(call).is_none() {
                continue;
            }
            let is_loader = |name: &str| LOADERS.contains(&name);
            call.as_function_call()
                .filter(|call| is_loader(&call.name))?;
            let result = results.get(&ContentPlace { message, content })?;
            let result = content_at(&messages, *result).filter(|result| is_success(result))?;
            let skill = result
                .additional_properties
                .get(SKILL_CONTEXT_NAME_KEY)?
                .as_str()?;
            let skill = same_name(skill);
            if skill.is_empty() {
                return None;
            }
            skills.insert(skill);
        }
    }
    (!skills.is_empty()).then_some(skills)
}

/// A name without its outer space and without its case.
fn same_name(name: &str) -> String {
    name.trim().to_uppercase().to_lowercase()
}
