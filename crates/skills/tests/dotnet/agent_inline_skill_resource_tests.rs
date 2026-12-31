//! `AgentInlineSkillResourceTests`: data that a function makes.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::{Json, ToolContext};
use agent_framework_skills::{InlineSkillResource, SkillResource};
use serde::Serialize;

use crate::support::text;

async fn read(resource: &InlineSkillResource) -> String {
    text(resource.read(ToolContext::default()).await)
}

#[tokio::test]
async fn read_async_delegate_invokes_each_time_async() {
    let calls = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&calls);
    let resource = InlineSkillResource::new("counter", move |_| {
        let count = counter.fetch_add(1, Ordering::Relaxed) + 1;
        std::future::ready(count.to_string())
    });
    let resource = resource.unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    for expected in ["1", "2", "3"] {
        assert_eq!(read(&resource).await, expected);
    }
}

#[derive(Serialize)]
struct SkillConfig {
    theme: &'static str,
    verbose: bool,
}

#[tokio::test]
async fn read_async_with_serializer_options_serializes_return_custom_type_async() {
    let resource = InlineSkillResource::new("config", async |_: ToolContext| {
        Json(SkillConfig {
            theme: "dark",
            verbose: true,
        })
    });
    let config = read(&resource.unwrap()).await;
    assert_eq!(config, r#"{"theme": "dark", "verbose": true}"#);
}
