use agent_framework_agent::ChatAgent;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{StopToken, ToolContext};
use agent_framework_testkit::{FakeClient, Reply, in_time};
use serde_json::json;

fn task() -> JsonMap {
    JsonMap::from_iter([("task".to_owned(), json!("work"))])
}

#[test]
fn create_from_agent_returns_invokable_function() {
    let agent = ChatAgent::builder(FakeClient::default()).name("Helper");
    let tool = agent.build().unwrap().to_tool().build().unwrap();
    let schema = &tool.spec().parameters;
    let fields = schema["properties"].as_object().unwrap();
    assert_eq!(fields.keys().collect::<Vec<_>>(), ["task"]);
    assert_eq!(fields["task"]["type"], "string");
    assert_eq!(schema["required"], json!(["task"]));
}

#[test]
fn create_from_agent_with_custom_options_overriding_null_agent_properties_uses_custom_options() {
    let agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
    assert!(agent.to_tool().build().is_err());
    let tool = agent.to_tool().name("custom").description("Custom text");
    let tool = tool.build().unwrap();
    assert_eq!(tool.name(), "custom");
    assert_eq!(tool.spec().description, "Custom text");
}

/// The run of the agent in the tool ends with the call: when somebody stops the outer run, and when somebody drops the call.
#[tokio::test]
async fn create_from_agent_when_function_invoked_with_cancellation_token_async_passes_cancellation_token_async()
 {
    for is_dropped in [false, true] {
        let client = FakeClient::new([Reply::Silent(Vec::new())]);
        let agent = ChatAgent::builder(client.clone()).name("helper");
        let tool = agent.build().unwrap().to_tool().build().unwrap();
        let stop = StopToken::new();
        let context = ToolContext {
            stop: stop.clone(),
            ..ToolContext::default()
        };
        let work = tokio::spawn(async move { tool.invoke(task(), context).await.is_err() });
        let count = client.clone();
        let reaches = async |number| {
            while count.open_requests() != number {
                tokio::task::yield_now().await;
            }
        };
        in_time(reaches(1)).await;
        if is_dropped {
            work.abort();
        } else {
            stop.stop("test");
            assert!(in_time(work).await.unwrap());
        }
        in_time(reaches(0)).await;
    }
}
