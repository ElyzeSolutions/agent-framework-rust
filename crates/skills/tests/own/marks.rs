//! The mark on a result that says which skill the text belongs to. Compaction reads it.

use std::io::Error as IoError;

use agent_framework_core::ToolContext;
use agent_framework_core::types::JsonMap;
use agent_framework_skills::{
    InlineSkillResource, InlineSkillScript, SKILL_CONTEXT_NAME, SkillsProvider,
};
use serde_json::{Value, json};

use crate::{call, skill, turn};

/// The JSON on the result of one call.
async fn mark_of(tool: &str, arguments: Value) -> JsonMap {
    let fails = async |_| Err::<String, _>(IoError::other("no"));
    let skill = skill("excel", "Tables.", "Body")
        .with_resource(InlineSkillResource::text("guide", "text").unwrap())
        .and_then(|skill| skill.with_resource(InlineSkillResource::new("broken", fails)?))
        .and_then(|skill| {
            skill.with_script(InlineSkillScript::without_arguments("run", async |_| "ok")?)
        });
    let turn = turn(&SkillsProvider::new([skill.unwrap()])).await;
    let context = ToolContext::default();
    let _ = call(&turn, tool, arguments, context.clone()).await;
    context.result_properties.take()
}

#[tokio::test]
async fn load_and_read_name_the_skill_in_its_own_spelling() {
    let load = mark_of("load_skill", json!({"skill_name": "EXCEL"})).await;
    let read = json!({"skill_name": "Excel", "resource_name": "GUIDE"});
    let read = mark_of("read_skill_resource", read).await;
    for mark in [load, read] {
        assert_eq!(Value::Object(mark), json!({SKILL_CONTEXT_NAME: "excel"}));
    }
}

#[tokio::test]
async fn an_error_and_a_script_have_no_mark() {
    for (tool, arguments) in [
        ("load_skill", json!({"skill_name": "word"})),
        ("load_skill", json!({"skill_name": " "})),
        (
            "read_skill_resource",
            json!({"skill_name": "excel", "resource_name": "none"}),
        ),
        (
            "read_skill_resource",
            json!({"skill_name": "excel", "resource_name": "broken"}),
        ),
        (
            "run_skill_script",
            json!({"skill_name": "excel", "script_name": "run"}),
        ),
    ] {
        let mark = mark_of(tool, arguments.clone()).await;
        assert!(mark.is_empty(), "{tool} {arguments}");
    }
}
