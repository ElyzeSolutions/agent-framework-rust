//! An agent leads the chat.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_orchestrations::GroupChatBuilder;
use agent_framework_testkit::ScriptedAgent;
use agent_framework_workflows::RunValues;
use serde_json::json;

use super::manager_agent;
use crate::common::{echo, outputs, pairs, streamed};

/// The JSON values that the manager gets in each run.
async fn seen(values: RunValues) -> Vec<JsonMap> {
    let manager = manager_agent();
    let builder = GroupChatBuilder::new([echo("agent")]);
    let builder = builder.manager_agent(Arc::<ScriptedAgent>::clone(&manager));
    let run = builder.build().unwrap().run("coordinate task".to_owned());
    streamed(run.values(values)).await;
    let requests = manager.requests();
    assert_eq!(requests.len(), 2);
    let values = requests.iter().map(|one| one.values.all_json().clone());
    values.collect()
}

#[tokio::test]
async fn test_agent_manager_receives_workflow_run_kwargs() {
    let values = RunValues::new().with("user_id", "user-123");
    for one in seen(values).await {
        assert_eq!(json!(one), json!({"user_id": "user-123"}));
    }
}

#[tokio::test]
async fn test_agent_manager_receives_resolved_global_and_specific_run_kwargs() {
    let values = RunValues::new()
        .with("shared", "G")
        .with("overridden", "global")
        .with_for("manager_agent", "specific", "M")
        .with_for("manager_agent", "overridden", "specific");
    let expected = json!({"shared": "G", "specific": "M", "overridden": "specific"});
    for one in seen(values).await {
        assert_eq!(json!(one), expected);
    }
}

#[tokio::test]
async fn test_agent_manager_receives_no_run_kwargs_when_none_supplied() {
    for one in seen(RunValues::new()).await {
        assert_eq!(one, JsonMap::new());
    }
}

/// The output of a chat whose manager writes these two answers.
async fn led_by(name: &str, first: &'static str, second: &'static str) -> Vec<(String, String)> {
    let manager = ScriptedAgent::new(name, move |run, _| if run == 1 { first } else { second });
    let builder = GroupChatBuilder::new([echo("agent")]).manager_agent(manager);
    let run = builder.build().unwrap().run("coordinate task".to_owned());
    outputs(&streamed(run).await)
}

#[tokio::test]
async fn test_agent_manager_handles_concatenated_json_output() {
    let first = concat!(
        r#"{"terminate": false, "reason": "invalid candidate", "next_speaker": "unknown", "final_message": null} "#,
        r#"{"terminate": false, "reason": "pick known participant", "next_speaker": "agent", "final_message": null}"#,
    );
    let second = r#"{"terminate": true, "reason": "Task complete", "next_speaker": null, "final_message": "concatenated manager final"}"#;
    let expected = [("concat_manager", "concatenated manager final")];
    let outputs = led_by("concat_manager", first, second).await;
    assert_eq!(outputs, pairs(&expected));
}

#[tokio::test]
async fn test_agent_manager_handles_fenced_json_output() {
    let first = "```json\n{\"terminate\": false, \"reason\": \"delegate\", \"next_speaker\": \"agent\", \"final_message\": null}\n```";
    let second = "```json\n{\n  \"terminate\": true,\n  \"reason\": \"Task complete\",\n  \"final_message\": \"fenced manager final\"\n}\n```";
    let expected = [("fenced_manager", "fenced manager final")];
    let outputs = led_by("fenced_manager", first, second).await;
    assert_eq!(outputs, pairs(&expected));
}
