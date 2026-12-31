//! The tools of the agent.

use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use agent_framework_testkit::tool;
use serde_json::json;

/// How long the tool `work` needs.
const WORK: Duration = Duration::from_millis(400);

pub(crate) fn all() -> Vec<Tool> {
    let nothing = json!({"type": "object", "properties": {}});
    let text = |values: &JsonMap, name: &str| {
        let text = values.get(name).and_then(|value| value.as_str());
        text.unwrap_or_default().to_owned()
    };
    vec![
        tool("get_weather", &["city"], move |values| {
            format!("Sunny in {}", text(values, "city"))
        }),
        tool("delete_file", &["path"], move |values| {
            format!("Deleted {}", text(values, "path"))
        })
        .needs_approval(),
        Tool::with_schema(
            "work",
            "Needs some time.",
            nothing.clone(),
            async |_: JsonMap, _| {
                tokio::time::sleep(WORK).await;
                "The work is done".to_owned()
            },
        ),
        // The caller runs it.
        Tool::declaration("locate", "Where the person is.", nothing),
    ]
}
