//! What an agent gets from the action, and where its answer goes.

use agent_framework_declarative::{AgentExternalInputRequest, WorkflowFactory};
use agent_framework_testkit::Logs;
use serde_json::{Value as Json, json};

use crate::support::agents::Scripted;
use crate::support::flow::{Flow, Ran, after};

/// Runs an agent that says this. The other fields of the action are free.
async fn call(says: &str, before: Json, fields: Json) -> (Ran, Vec<String>) {
    let agent = Scripted::saying(says);
    let mut action = json!({"kind": "InvokeAzureAgent", "agent": {"name": "Brain"}});
    let all = action.as_object_mut().unwrap();
    all.extend(fields.as_object().unwrap().clone());
    let factory = WorkflowFactory::new().shared_agent("Brain", agent.shared());
    let definition = json!({"actions": after(before, json!([action]))});
    let ran = Flow::with(factory, definition)
        .run("start".to_owned())
        .await;
    (ran, agent.input(0))
}

/// The value of `output.responseObject`.
async fn object(says: &str) -> Json {
    let output = json!({"output": {"autoSend": false, "responseObject": "Local.Result"}});
    let before = json!({"Local.Result": {"allow": true}});
    call(says, before, output)
        .await
        .0
        .get("Local.Result")
        .clone()
}

/// Says a text that is no JSON, and gives the question for more input.
async fn asks(says: &str, when: &str) -> Option<AgentExternalInputRequest> {
    let before = json!({"Local.Result": {"IsResolved": false}, "Local.ResultBackup": true});
    let fields = json!({
        "input": {"externalLoop": {"when": when}},
        "output": {"autoSend": false, "responseObject": "Local.Result"},
    });
    call(says, before, fields).await.0.requests().pop()
}

#[tokio::test]
async fn auto_send_defaults_to_true_and_honors_explicit_value_async() {
    for (output, expected) in [
        (json!({}), vec!["response"]),
        (json!({"autoSend": true}), vec!["response"]),
        (json!({"autoSend": false}), vec![]),
    ] {
        let (ran, _) = call("response", json!({}), json!({"output": output})).await;
        assert_eq!(ran.outputs(), expected, "{output}");
    }
}

/// .NET gives the arguments to its service. As in Python, the agent reads them in its message.
#[tokio::test]
async fn multiple_named_arguments_are_all_bound_async() {
    let input = json!({"input": {"arguments": {"a": "alpha", "b": "beta"}}});
    let (_, read) = call("acknowledged", json!({}), input).await;
    assert_eq!(read, ["a: alpha\nb: beta"]);
}

#[tokio::test]
async fn record_valued_argument_is_bound_as_record_async() {
    let before = json!({"Local.R": {"a": "alpha", "b": "beta"}});
    let input = json!({"input": {"arguments": {"input": "=Local.R"}}});
    let (_, read) = call("acknowledged", before, input).await;
    assert_eq!(read, ["input: {\"a\":\"alpha\",\"b\":\"beta\"}"]);
}

#[tokio::test]
async fn inline_record_expression_argument_is_bound_as_record_async() {
    let input = json!({"input": {"arguments": {"input": "={ a: \"alpha\", b: \"beta\" }"}}});
    let (_, read) = call("acknowledged", json!({}), input).await;
    assert_eq!(read, ["input: {\"a\":\"alpha\",\"b\":\"beta\"}"]);
}

/// A program registers its agents itself, so a version in the definition can choose nothing. A warning says so.
#[tokio::test]
async fn declared_agent_version_is_forwarded_async() {
    let logs = Logs::start();
    let agent = json!({"agent": {"name": "Brain", "version": 7}});
    let (ran, _) = call("response", json!({}), agent).await;
    assert_eq!(ran.outputs(), ["response"]);
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains("agent.version"), "{warnings}");
}

#[tokio::test]
async fn json_object_output_assigns_record_async() {
    let value = object("{ \"a\": \"alpha\", \"b\": \"beta\" }").await;
    assert_eq!(value, json!({"a": "alpha", "b": "beta"}));
}

#[tokio::test]
async fn json_array_output_assigns_list_async() {
    assert_eq!(
        object("[\"alpha\",\"beta\"]").await,
        json!(["alpha", "beta"])
    );
}

#[tokio::test]
async fn empty_json_array_output_assigns_empty_list_async() {
    assert_eq!(object("[]").await, json!([]));
}

#[tokio::test]
async fn json_scalar_output_assigns_scalar_async() {
    assert_eq!(object("42").await, json!(42));
}

/// The old value never stays. As in Python, a text that is no JSON is the value itself, and a list can have any items.
#[tokio::test]
async fn invalid_response_object_output_clears_previous_value_async() {
    assert_eq!(object("").await, Json::Null);
    assert_eq!(object("hello world").await, json!("hello world"));
    assert_eq!(object("[\"alpha\",1]").await, json!(["alpha", 1]));
    assert_eq!(object("[[1,2],[3,4]]").await, json!([[1, 2], [3, 4]]));
}

#[tokio::test]
async fn blank_response_object_output_evaluates_external_loop_when_possible_async() {
    for (says, when, expected) in [
        ("null", "=IsBlank(Local.Result)", true),
        ("not json", "=IsBlank(Local.Result)", false),
        ("not json", "=Local.ResultBackup", true),
    ] {
        let question = asks(says, when).await;
        assert_eq!(question.is_some(), expected, "{when}");
        if let Some(question) = question {
            assert_eq!(question.agent_response, says);
        }
    }
    // The answer is a text here, so it has no field. This is an error and not a silent no.
    let agent = Scripted::saying("not json");
    let factory = WorkflowFactory::new().shared_agent("Brain", agent.shared());
    let flow = Flow::with(
        factory,
        json!({"actions": [{
            "kind": "InvokeAzureAgent",
            "agent": {"name": "Brain"},
            "input": {"externalLoop": {"when": "=Local.Result.IsResolved"}},
            "output": {"responseObject": "Local.Result"},
        }]}),
    );
    let error = flow.try_run("start".to_owned()).await.err().unwrap();
    assert!(error.to_string().contains("'IsResolved'"), "{error}");
}

#[tokio::test]
async fn invalid_response_object_output_still_evaluates_independent_external_loop_async() {
    let question = asks("not json", "=Upper(\"continue\") <> \"EXIT\"").await;
    assert_eq!(question.unwrap().agent_response, "not json");
}

/// A formula that nobody can compute stops the action. It never counts as false.
#[tokio::test]
async fn invalid_response_object_output_does_not_suppress_independent_external_loop_failure_async()
{
    let agent = Scripted::saying("not json");
    let factory = WorkflowFactory::new().shared_agent("Brain", agent.shared());
    let flow = Flow::with(
        factory,
        json!({"actions": [{
            "kind": "InvokeAzureAgent",
            "agent": {"name": "Brain"},
            "input": {"externalLoop": {"when": "=UnknownFunction()"}},
            "output": {"responseObject": "Local.Result"},
        }]}),
    );
    let error = flow
        .try_run("start".to_owned())
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("UnknownFunction"), "{error}");
}

#[tokio::test]
async fn non_object_json_output_without_response_object_does_not_throw_async() {
    let (ran, _) = call("[\"alpha\",\"beta\"]", json!({}), json!({})).await;
    assert_eq!(ran.outputs(), ["[\"alpha\",\"beta\"]"]);
}
