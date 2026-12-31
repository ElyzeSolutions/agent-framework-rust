//! `AgentInlineSkillScriptTests`: a script with types of the program.

use agent_framework_core::{Json, ToolContext};
use agent_framework_skills::{InlineSkillScript, SkillScript};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::support::{skill, text};

#[derive(Deserialize, JsonSchema)]
struct Arguments {
    request: LookupRequest,
}

#[derive(Deserialize, JsonSchema)]
struct LookupRequest {
    query: String,
    max_results: u32,
}

#[derive(Serialize)]
struct LookupResponse {
    items: Vec<String>,
    total_count: u32,
}

#[tokio::test]
async fn run_async_with_serializer_options_marshals_custom_types_async() {
    let script = InlineSkillScript::new("lookup", async |arguments: Arguments| {
        let LookupRequest { query, max_results } = arguments.request;
        Json(LookupResponse {
            items: vec![format!("{query}-1"), format!("{query}-2")],
            total_count: max_results,
        })
    });
    let arguments = json!({"request": {"query": "test", "max_results": 5}});
    let script = script.unwrap();
    let skill = skill("test-skill");
    let output = script.run(&skill, arguments, ToolContext::default());
    assert_eq!(
        text(output.await),
        r#"{"items": ["test-1", "test-2"], "total_count": 5}"#
    );
}
