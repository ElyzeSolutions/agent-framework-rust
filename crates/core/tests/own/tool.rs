//! Tools: arguments, limits, and lists.

use std::num::NonZeroU32;

use agent_framework_core::types::{Content, ErrorKind, JsonMap};
use agent_framework_core::{Json, LiveTools, Tool, ToolContext, ToolError};
use serde_json::{Value, json};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct City {
    /// The name of the city.
    name: String,
    days: Option<u8>,
}

fn weather() -> Tool {
    Tool::new("weather", "The weather in a city.", async |city: City| {
        Json(json!({"city": city.name, "days": city.days.unwrap_or(1)}))
    })
}

fn map(value: Value) -> JsonMap {
    let Value::Object(map) = value else {
        panic!("not a map")
    };
    map
}

async fn call(tool: &Tool, arguments: Value) -> Result<String, ToolError> {
    let contents = tool.invoke(map(arguments), ToolContext::default()).await?;
    Ok(contents.iter().filter_map(Content::as_text).collect())
}

#[tokio::test]
async fn the_schema_and_the_arguments_come_from_one_type() {
    let tool = weather();
    let schema = &tool.spec().parameters;
    assert_eq!(
        schema["properties"]["name"]["description"],
        "The name of the city."
    );
    assert_eq!(schema["required"], json!(["name"]));
    let text = call(&tool, json!({"name": "Geneva", "days": 2}))
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"city": "Geneva", "days": 2})
    );
}

#[tokio::test]
async fn wrong_arguments_name_the_place_and_change_no_counter() {
    let tool = weather().max_calls(NonZeroU32::MIN);
    let Err(ToolError::InvalidArguments(error)) = call(&tool, json!({})).await else {
        panic!("the tool ran without a name");
    };
    assert_eq!(
        (error.path.as_str(), error.rule.as_str()),
        ("name", "is required")
    );
    assert_eq!(tool.call_count(), 0);
    call(&tool, json!({"name": "Bern"})).await.unwrap();
    assert!(matches!(
        call(&tool, json!({"name": "Bern"})).await,
        Err(ToolError::Refused(_))
    ));
}

/// The calls run on four threads, so they really look at the counter at the same time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_calls_never_pass_a_limit() {
    let wait = async |_: City| tokio::task::yield_now().await;
    let block = |_: City| std::thread::sleep(std::time::Duration::from_millis(1));
    for tool in [
        Tool::new("wait", "", wait),
        Tool::new_blocking("block", "", block),
    ] {
        let tool = tool.max_calls(NonZeroU32::new(3).unwrap());
        let calls = (0..50).map(|_| {
            let tool = tool.clone();
            tokio::spawn(async move { call(&tool, json!({"name": "Bern"})).await })
        });
        let results = futures_util::future::join_all(calls).await;
        let good = results
            .iter()
            .filter(|result| result.as_ref().unwrap().is_ok());
        assert_eq!(good.count(), 3);
        assert_eq!(tool.call_count(), 3);
    }
}

#[tokio::test]
async fn an_error_of_the_tool_keeps_its_type() {
    let tool = Tool::with_schema("read", "", json!({}), async |_: JsonMap, _| {
        std::fs::read_to_string("/there/is/no/such/file")
    });
    let Err(ToolError::Failed(error)) = call(&tool, json!({})).await else {
        panic!("the file was there");
    };
    assert_eq!(error.kind(), ErrorKind::Other);
    let source: &std::io::Error = error.downcast_ref().unwrap();
    assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(tool.failure_count(), 1);
}

#[test]
fn a_list_takes_all_tools_or_none() {
    let (first, second) = (weather(), weather());
    let tools = LiveTools::new(vec![first.clone()]);
    tools.add(&[first]).unwrap();
    assert_eq!(
        tools.snapshot().len(),
        1,
        "the same tool two times is one tool"
    );
    let other = Tool::declaration("other", "", json!({}));
    let error = tools.add(&[other, second]).unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("Duplicate tool name 'weather'")
    );
    assert_eq!(tools.snapshot().len(), 1);
}

#[test]
fn the_same_schema_always_has_the_same_bytes() {
    let one = Tool::declaration(
        "a",
        "",
        json!({"type": "object", "properties": {"b": {"type": "string", "x": 1}, "a": {}}}),
    );
    let two = Tool::declaration(
        "a",
        "",
        json!({"properties": {"a": {}, "b": {"x": 1, "type": "string"}}, "type": "object"}),
    );
    assert_eq!(
        one.spec().parameters.to_string(),
        two.spec().parameters.to_string()
    );
}

#[tokio::test]
async fn a_tool_puts_json_on_its_result_beside_the_contents() {
    let tool = Tool::with_schema(
        "load",
        "",
        json!({"type": "object"}),
        async |_: JsonMap, context: ToolContext| {
            context.result_properties.set("source", "a");
            context.result_properties.set("source", "b");
            "text"
        },
    );
    let context = ToolContext::default();
    let contents = tool.invoke(JsonMap::new(), context.clone()).await.unwrap();
    assert_eq!(contents[0].as_text(), Some("text"));
    assert!(contents[0].additional_properties.is_empty());
    let properties = context.result_properties.take();
    assert_eq!(Value::Object(properties), json!({"source": "b"}));
    assert!(context.result_properties.take().is_empty());
}
