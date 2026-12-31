//! A tool that says that it failed: the program gets the whole result, and nobody else.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Error, FunctionCall, JsonMap};
use agent_framework_core::{AgentExt, ToolContext, ToolError, Values};
use agent_framework_mcp::FailedResult;
use agent_framework_testkit::{FakeClient, answer, in_time, say};
use serde_json::{Value, json};

use crate::support::fake::{FakeServer, tool};
use crate::support::record::Recorder;
use crate::support::{find, object, run_with};

/// A part of the result that the text of the error does not have.
const PRIVATE: &str = "order-4711";

fn failure() -> Value {
    json!({
        "content": [{"type": "text", "text": "No such order"}],
        "isError": true,
        "_meta": {"source": PRIVATE},
    })
}

fn failing() -> FakeServer {
    let fake = FakeServer::new().with_tools([tool("a")]);
    fake.on("tools/call", |_| Ok(failure()))
}

fn check(error: &Error) {
    assert_eq!(error.message(), "No such order");
    let whole = error.detail::<FailedResult>().expect("no result");
    assert_eq!(*whole.json(), object(failure()));
    for text in [
        format!("{error} {error:?} {error:#?}"),
        format!("{whole:?} {whole:#?}"),
    ] {
        assert!(!text.contains(PRIVATE), "{text}");
    }
}

#[tokio::test]
async fn a_call_of_the_program_gets_the_whole_result_with_the_error() {
    let server = failing().server();
    let values = Values::new();
    let call = server.call_tool("a", JsonMap::new(), &values);
    check(&in_time(call).await.unwrap_err());
}

#[tokio::test]
async fn a_tool_of_a_run_gives_the_whole_result_with_the_error() {
    let server = failing().server();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    let call = run_with(find(&tools, "a"), json!({}), ToolContext::default());
    let Err(ToolError::Failed(error)) = in_time(call).await else {
        panic!("the tool did not fail");
    };
    check(&error);
}

#[tokio::test]
async fn neither_the_model_nor_a_log_gets_the_whole_result() {
    let (recorder, _guard) = Recorder::start();
    let server = failing().builder().traces_sensitive_data(true);
    let server = server.build().unwrap();
    let call = answer(vec![FunctionCall::new("c1", "a", "{}").into()]);
    let client = FakeClient::new([call, say("done")]);
    let agent = ChatAgent::builder(client.clone()).tool_source(server);
    let agent = agent.build().unwrap();
    in_time(agent.run("hello")).await.unwrap();
    let requests = client.requests();
    let contents = requests[1].messages.visible();
    let contents = contents.flat_map(|message| message.contents.iter());
    // The properties around it are for the program, and no client sends them.
    let results: Vec<_> = contents.filter_map(Content::as_function_result).collect();
    assert_eq!(results.len(), 1);
    let seen = format!("{:?}", results[0]);
    assert!(!seen.contains(PRIVATE), "{seen}");
    let log = recorder.everything();
    assert!(!log.contains(PRIVATE), "{log}");
}
