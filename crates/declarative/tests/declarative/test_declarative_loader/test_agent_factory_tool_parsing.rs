use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{AgentExt as _, Tool, ToolContext, ToolError, ToolRunner};
use agent_framework_declarative::{AgentFactory, AllowedValues, Binding, ToolDefinition, ToolKind};
use agent_framework_testkit::{FakeClient, answer, contents, failing_tool, in_time, tool};
use serde_json::json;

use crate::support::text;

/// Makes the tool `declarative_action` on the tool `registered_action` of the program.
fn wrapped(registered: &Tool) -> Tool {
    let factory = AgentFactory::new().binding("registered_action", registered.clone());
    factory.tool_of(&action()).unwrap()
}

fn action() -> ToolDefinition {
    ToolDefinition {
        name: text("declarative_action"),
        bindings: vec![Binding {
            name: text("registered_action"),
            input: None,
        }],
        kind: ToolKind::Function {
            parameters: None,
            strict: false,
        },
        ..ToolDefinition::default()
    }
}

async fn call(tool: &Tool) -> Result<Vec<Content>, ToolError> {
    in_time(tool.invoke(JsonMap::new(), ToolContext::default())).await
}

fn refused(result: Result<Vec<Content>, ToolError>) -> String {
    match result {
        Err(ToolError::Refused(text)) => text,
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_parse_tools_returns_none_for_empty_list() {
    let factory = AgentFactory::new().client(FakeClient::default());
    for yaml in ["{kind: Prompt}", "{kind: Prompt, tools: []}"] {
        let agent = factory.agent_from_yaml(yaml).unwrap();
        assert!(agent.options().tools.is_empty());
    }
}

#[test]
fn test_parse_function_tool_with_bindings() {
    let yaml = "
kind: Prompt
name: TestAgent
instructions: Test agent
tools:
  - kind: function
    name: my_function
    description: A test function
    bindings:
      - name: my_binding
";
    let factory = AgentFactory::new().client(FakeClient::default());
    let factory = factory.binding("my_binding", tool("other", &[], |_| "result".to_owned()));
    let agent = factory.agent_from_yaml(yaml).unwrap();
    let [tool] = agent.options().tools.as_slice() else {
        panic!("not one tool")
    };
    assert_eq!(tool.name(), "my_function");
    assert_eq!(tool.spec().description, "A test function");
    assert!(matches!(tool.runner(), ToolRunner::Local(_)));
}

#[tokio::test]
async fn test_parse_registered_function_tool_preserves_policy() {
    let one = std::num::NonZeroU32::MIN;
    let registered = tool("registered_action", &[], |_| "done".to_owned())
        .needs_approval()
        .with_kind("sensitive")
        .max_calls(one)
        .max_failures(one)
        .with_property("security", json!({"integrity": "trusted"}));
    for allowed in [
        AllowedValues::none(),
        AllowedValues::none().with("NAME", "x"),
    ] {
        let factory = AgentFactory::new()
            .binding("registered_action", registered.clone())
            .allowed_values(allowed);
        let wrapped = factory
            .tool_of(&ToolDefinition {
                description: text("Declarative description"),
                ..action()
            })
            .unwrap();
        let (spec, known) = (wrapped.spec(), registered.spec());
        assert_eq!(wrapped.name(), "declarative_action");
        assert_eq!(spec.description, "Declarative description");
        assert!(spec.needs_approval);
        assert_eq!(spec.kind, known.kind);
        assert_eq!(spec.additional_properties, known.additional_properties);
        assert_eq!((spec.max_calls, spec.max_failures), (None, None));

        let request = Content::function_call("call-1", "declarative_action", "{}");
        let client = FakeClient::new([answer(vec![request])]);
        let agent = agent_framework_agent::ChatAgent::builder(client).tools([wrapped]);
        let agent = agent.build().unwrap();
        let answer = in_time(agent.run("Run the sensitive action."))
            .await
            .unwrap();
        let contents = contents(&answer.messages);
        let requests = contents
            .iter()
            .filter(|one| one.as_approval_request().is_some());
        assert_eq!(requests.count(), 1);
        assert_eq!(registered.call_count(), 0);
    }
}

#[tokio::test]
async fn test_parse_registered_function_tool_keeps_invocation_limit() {
    let registered = tool("registered_action", &[], |_| "done".to_owned());
    let registered = registered.max_calls(std::num::NonZeroU32::MIN);
    let wrapped = wrapped(&registered);
    let answer = call(&wrapped).await.unwrap();
    assert_eq!(answer[0].as_text(), Some("done"));
    let text = refused(call(&wrapped).await);
    assert!(text.contains("maximum invocation limit"), "{text}");
    assert_eq!(registered.call_count(), 1);
    assert_eq!(wrapped.spec().max_calls, None);
}

#[tokio::test]
async fn test_parse_registered_function_tool_keeps_exception_limit() {
    let registered = failing_tool("registered_action", "boom");
    let registered = registered.max_failures(std::num::NonZeroU32::MIN);
    let wrapped = wrapped(&registered);
    let Err(ToolError::Failed(error)) = call(&wrapped).await else {
        panic!("no failure")
    };
    assert!(error.to_string().contains("boom"), "{error}");
    let text = refused(call(&wrapped).await);
    assert!(text.contains("maximum exception limit"), "{text}");
    assert_eq!(registered.failure_count(), 1);
    assert_eq!(wrapped.spec().max_failures, None);
}

#[tokio::test]
async fn test_parse_registered_function_tool_keeps_parser_exception_limit() {
    let registered = tool("registered_action", &[], |_| "done".to_owned());
    let registered = registered
        .with_result_parser(|_| Err::<String, _>(ToolError::message("parser failed")))
        .max_failures(std::num::NonZeroU32::MIN);
    let wrapped = wrapped(&registered);
    let Err(ToolError::Failed(error)) = call(&wrapped).await else {
        panic!("no failure")
    };
    assert!(error.to_string().contains("parser failed"), "{error}");
    let text = refused(call(&wrapped).await);
    assert!(text.contains("maximum exception limit"), "{text}");
    assert_eq!(
        (registered.call_count(), registered.failure_count()),
        (1, 1)
    );
}

#[test]
fn test_parse_file_search_tool_with_all_options() {
    let yaml = "
kind: Prompt
name: TestAgent
instructions: Test agent
tools:
  - kind: file_search
    name: search
    description: Search files
    vectorStoreIds:
      - vs_123
    ranker: semantic
    scoreThreshold: 0.8
    maximumResultCount: 10
    filters:
      type: document
";
    let factory = AgentFactory::new().client(FakeClient::default());
    let agent = factory.agent_from_yaml(yaml).unwrap();
    let ToolRunner::Service(json) = agent.options().tools[0].runner() else {
        panic!("no tool of the service")
    };
    let expected = json!({
        "type": "file_search",
        "vector_store_ids": ["vs_123"],
        "max_num_results": 10,
        "description": "Search files",
        "ranker": "semantic",
        "score_threshold": 0.8,
        "filters": {"type": "document"},
    });
    assert_eq!(serde_json::Value::Object((**json).clone()), expected);
}

#[test]
fn test_parse_unsupported_tool_kind_raises() {
    let tool = ToolDefinition {
        name: text("test"),
        kind: ToolKind::Custom {
            connection: None,
            options: agent_framework_declarative::Record::new(),
        },
        ..ToolDefinition::default()
    };
    let error = AgentFactory::new().tool_of(&tool).unwrap_err();
    assert_eq!(error.message(), "Unsupported tool kind: custom");
}
