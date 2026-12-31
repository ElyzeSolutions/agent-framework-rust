//! The three tools of the model.

use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{ArgumentError, Tool, ToolContext, ToolError};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tracing::{error, info};

use super::{LOAD_SKILL, READ_SKILL_RESOURCE, RUN_SKILL_SCRIPT, SKILL_CONTEXT_NAME};
use crate::Skill;
use crate::skill::is_same_name;

/// The skills of one run.
pub(super) type Skills = Arc<[Arc<dyn Skill>]>;
type Output = Result<Vec<Content>, ToolError>;

pub(super) fn load_skill(skills: &Skills) -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "skill_name": {"type": "string", "description": "The name of the skill to load."},
        },
        "required": ["skill_name"],
        "additionalProperties": false,
    });
    let skills = Arc::clone(skills);
    Tool::with_schema(
        LOAD_SKILL,
        "Loads the full instructions for a specific skill.",
        schema,
        move |arguments, context| load(Arc::clone(&skills), arguments, context),
    )
}

pub(super) fn read_skill_resource(skills: &Skills) -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "skill_name": {"type": "string", "description": "The name of the skill."},
            "resource_name": {"type": "string", "description": "The name of the resource."},
        },
        "required": ["skill_name", "resource_name"],
        "additionalProperties": false,
    });
    let skills = Arc::clone(skills);
    Tool::with_schema(
        READ_SKILL_RESOURCE,
        "Reads a resource associated with a skill, such as references, assets, or dynamic data.",
        schema,
        move |arguments, context| read(Arc::clone(&skills), arguments, context),
    )
}

pub(super) fn run_skill_script(skills: &Skills) -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "skill_name": {"type": "string", "description": "The name of the skill."},
            "script_name": {
                "type": "string",
                "description": "The name of the script to run as listed in the skill, preserving any directory prefix exactly as \
                                shown. Do not add or remove path prefixes.",
            },
            "args": {
                "oneOf": [
                    {
                        "type": "object",
                        "additionalProperties": true,
                        "description": "Named arguments as key-value pairs (e.g. {\"length\": 24, \"uppercase\": true}).",
                    },
                    {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "Positional CLI arguments as a string array (e.g. [\"input.docx\", \"--output\", \
                                        \"result.idx\"]).",
                    },
                    {"type": "null"},
                ],
                "default": null,
                "description": "Arguments to pass to the script. Use an array of strings for CLI-style positional arguments (e.g. \
                                [\"input.docx\", \"--output\", \"result.idx\"]), or an object for named parameters (e.g. \
                                {\"length\": 24, \"uppercase\": true}). How these values are mapped to the underlying script is \
                                determined by the script implementation or configured runner.",
            },
        },
        "required": ["skill_name", "script_name"],
        "additionalProperties": false,
    });
    let skills = Arc::clone(skills);
    Tool::with_schema(
        RUN_SKILL_SCRIPT,
        "Runs a script associated with a skill.",
        schema,
        move |arguments, context| run(Arc::clone(&skills), arguments, context),
    )
}

#[derive(Deserialize)]
struct SkillName {
    skill_name: String,
}

#[derive(Deserialize)]
struct ResourceName {
    skill_name: String,
    resource_name: String,
}

#[derive(Deserialize)]
struct ScriptCall {
    skill_name: String,
    script_name: String,
    #[serde(default)]
    args: Value,
}

fn typed<A: DeserializeOwned>(arguments: JsonMap) -> Result<A, ToolError> {
    let arguments = serde_json::from_value(Value::Object(arguments));
    arguments.map_err(|error| ArgumentError::from(&error).into())
}

/// A wrong name is a normal answer: the model reads it and tries another name.
fn wrong(text: impl Into<String>) -> Vec<Content> {
    vec![Content::text(text.into())]
}

pub(super) fn find(skills: &[Arc<dyn Skill>], name: &str) -> Option<Arc<dyn Skill>> {
    let is_it = |skill: &&Arc<dyn Skill>| is_same_name(skill.frontmatter().name(), name);
    skills.iter().find(is_it).cloned()
}

fn is_blank(name: &str) -> bool {
    name.trim().is_empty()
}

const NO_SKILL_NAME: &str = "Error: Skill name cannot be empty.";

fn no_skill(name: &str) -> Vec<Content> {
    wrong(format!("Error: Skill '{name}' not found."))
}

/// Says on the result which skill the text belongs to. Compaction finds the texts of a skill with it. The model does not see it.
fn mark(context: &ToolContext, skill: &dyn Skill) {
    context
        .result_properties
        .set(SKILL_CONTEXT_NAME, skill.frontmatter().name());
}

async fn load(skills: Skills, arguments: JsonMap, context: ToolContext) -> Output {
    let SkillName { skill_name } = typed(arguments)?;
    if is_blank(&skill_name) {
        return Ok(wrong(NO_SKILL_NAME));
    }
    let Some(skill) = find(&skills, &skill_name) else {
        return Ok(no_skill(&skill_name));
    };
    info!("Loading skill '{skill_name}'");
    let text = skill.content().await?;
    mark(&context, &*skill);
    Ok(vec![Content::text(text.as_ref())])
}

async fn read(skills: Skills, arguments: JsonMap, context: ToolContext) -> Output {
    let ResourceName {
        skill_name,
        resource_name,
    } = typed(arguments)?;
    if is_blank(&skill_name) {
        return Ok(wrong(NO_SKILL_NAME));
    }
    if is_blank(&resource_name) {
        return Ok(wrong("Error: Resource name cannot be empty."));
    }
    let Some(skill) = find(&skills, &skill_name) else {
        return Ok(no_skill(&skill_name));
    };
    let Some(resource) = skill.resource(&resource_name).await? else {
        return Ok(wrong(format!(
            "Error: Resource '{resource_name}' not found in skill '{skill_name}'."
        )));
    };
    let output = resource.read(context.clone()).await;
    match &output {
        Ok(_) => mark(&context, &*skill),
        Err(ToolError::Failed(_)) => {
            // The text of the error can hold private data, so it is not in the log.
            error!("Error reading resource '{resource_name}' in skill '{skill_name}'");
        }
        Err(_) => {}
    }
    output
}

async fn run(skills: Skills, arguments: JsonMap, context: ToolContext) -> Output {
    let ScriptCall {
        skill_name,
        script_name,
        args,
    } = typed(arguments)?;
    if is_blank(&skill_name) {
        return Ok(wrong(NO_SKILL_NAME));
    }
    if is_blank(&script_name) {
        return Ok(wrong("Error: Script name cannot be empty."));
    }
    let Some(skill) = find(&skills, &skill_name) else {
        return Ok(no_skill(&skill_name));
    };
    let Some(script) = skill.script(&script_name).await? else {
        return Ok(wrong(format!(
            "Error: Script '{script_name}' not found in skill '{skill_name}'."
        )));
    };
    let output = script.run(&*skill, args, context).await;
    if let Err(ToolError::Failed(_)) = &output {
        error!("Error running script '{script_name}' in skill '{skill_name}'");
    }
    output
}
