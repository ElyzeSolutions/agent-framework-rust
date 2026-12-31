use agent_framework_core::{ContextProvider, Tool, Turn};
use agent_framework_tools::code_act::{CodeActError, CodeActOptions, CodeActProvider};

use crate::code::{function, python};
use crate::sample::tool;

fn forecast(description: &str) -> Tool {
    tool("forecast", description)
}

fn options(tools: Vec<Tool>) -> CodeActOptions {
    CodeActOptions {
        tools,
        ..CodeActOptions::default()
    }
}

async fn description(provider: &CodeActProvider) -> String {
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    turn.tools[0].spec().description.clone()
}

#[tokio::test]
async fn invoking_async_uses_current_registry_without_changing_earlier_snapshot_async() {
    let options = options(vec![forecast("Original forecast.")]);
    let provider = CodeActProvider::new(python(), options).unwrap();
    let mut first = Turn::default();
    provider.before_run(&mut first).await.unwrap();
    let new = forecast("Updated forecast.");
    provider.add_tools([new.clone()]).unwrap();
    let second = description(&provider).await;
    let first = &first.tools[0].spec().description;

    let [known] = provider.tools().try_into().unwrap();
    assert!(known.is_same(&new));
    assert!(first.contains("Original") && !first.contains("Updated"));
    assert!(second.contains("Updated") && !second.contains("Original"));
}

#[test]
fn standalone_function_keeps_construction_time_tool_description() {
    let mut tools = vec![forecast("Original forecast.")];
    let function = function(options(tools.clone()));
    tools[0] = forecast("Updated forecast.");
    let description = &function.spec().description;
    assert!(description.contains("Original forecast."));
    assert!(!description.contains(&tools[0].spec().description));
}

#[tokio::test]
async fn disposed_provider_rejects_registry_changes_and_new_contexts_async() {
    let original = forecast("Original forecast.");
    let options = options(vec![original.clone()]);
    let provider = CodeActProvider::new(python(), options).unwrap();
    provider.close();
    let is_closed = |result| matches!(result, Err(CodeActError::Closed));
    assert!(is_closed(provider.add_tools([forecast("Updated")])));
    assert!(is_closed(provider.remove_tools(&["forecast"])));
    assert!(is_closed(provider.clear_tools()));
    assert!(is_closed(provider.add_file_mounts([])));
    assert!(is_closed(provider.remove_file_mounts(&["/a"])));
    assert!(is_closed(provider.clear_file_mounts()));
    let mut turn = Turn::default();
    let error = provider.before_run(&mut turn).await.unwrap_err();
    assert!(matches!(error.downcast_ref(), Some(CodeActError::Closed)));
    assert!(turn.tools.is_empty() && turn.instructions.is_empty());
    let [known] = provider.tools().try_into().unwrap();
    assert!(known.is_same(&original));
}
