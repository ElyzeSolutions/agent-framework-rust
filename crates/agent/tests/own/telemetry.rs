//! Spans of runs in cases that Microsoft does not test.

use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_core::types::{ChatResponse, Content, Message, Role, UsageDetails};
use agent_framework_core::{AgentExt as _, Session, Tool};
use agent_framework_testkit::{
    FakeClient, Recorder, Recording, SpanRecord, answer, failing_tool, in_time, say, tool,
};
use futures_util::StreamExt as _;

fn telemetry(recording: &Recording, sensitive: &str) -> Telemetry {
    let variables = [("ENABLE_SENSITIVE_DATA", sensitive)];
    recording.telemetry(&variables).unwrap()
}

fn costs(response: ChatResponse, tokens: i64) -> ChatResponse {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, tokens)
        .with(UsageDetails::OUTPUT, tokens);
    ChatResponse {
        usage_details: Some(usage),
        ..response
    }
}

fn wants(tool: &str, arguments: &str) -> ChatResponse {
    answer(vec![Content::function_call("call", tool, arguments)])
}

fn agent(name: &str, client: &FakeClient, tool: Option<Tool>) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).name(name);
    match tool {
        Some(tool) => agent.tools(tool).build().unwrap(),
        None => agent.build().unwrap(),
    }
}

fn tokens(span: &SpanRecord) -> [Option<String>; 2] {
    [names::INPUT_TOKENS, names::OUTPUT_TOKENS].map(|name| span.get(name))
}

/// Someone who adds up the runs counts each token one time.
#[tokio::test]
async fn the_tokens_of_an_inner_agent_are_not_in_the_outer_sum() {
    let recording = Recorder::start();
    let inner = agent("inner", &FakeClient::new([costs(say("sunny"), 100)]), None);
    let inner = inner.as_tool().build().unwrap();
    let replies = [
        costs(wants("inner", r#"{"task": "weather"}"#), 1),
        costs(say("It is sunny."), 2),
    ];
    let outer = agent("outer", &FakeClient::new(replies), Some(inner));
    let run = outer.run("hi").value(telemetry(&recording, "false"));
    in_time(run).await.unwrap();
    let outer = recording.span("invoke_agent outer");
    assert_eq!(tokens(&outer), [Some("3".to_owned()), Some("3".to_owned())]);
    let inner = recording.span("invoke_agent inner");
    let wanted = Some("100".to_owned());
    assert_eq!(tokens(&inner), [wanted.clone(), wanted]);
    let tool = recording.span("execute_tool");
    assert!(tool.is_in(&outer) && inner.is_in(&tool));
}

/// The person answers later, in a new run.
#[tokio::test]
async fn a_tool_runs_after_the_approval_in_the_span_of_the_new_run() {
    let recording = Recorder::start();
    let guarded = tool("guarded", &[], |_| "done".to_owned()).needs_approval();
    let client = FakeClient::new([wants("guarded", "{}"), say("All done.")]);
    let agent = agent("asks", &client, Some(guarded));
    let session = Session::new();
    let run = agent.run("hi").session(&session);
    let response = in_time(run.value(telemetry(&recording, "false")))
        .await
        .unwrap();
    assert!(
        !recording
            .names()
            .iter()
            .any(|name| name.starts_with("execute_tool"))
    );
    let request = response.user_input_requests().next().unwrap();
    let yes = request.to_approval_response(true).unwrap();
    recording.clear();

    let run = agent.run(Message::new(Role::USER, vec![yes]));
    let run = run.session(&session).value(telemetry(&recording, "false"));
    in_time(run).await.unwrap();
    let run = recording.span("invoke_agent");
    let tool = recording.span("execute_tool guarded");
    let chat = recording.span("chat");
    assert!(tool.is_in(&run) && chat.is_in(&run));
    // The tool comes first.
    let names = recording.names();
    let place = |name: &str| names.iter().position(|one| one.starts_with(name));
    assert!(place("execute_tool") < place("chat"));
}

#[tokio::test]
async fn three_runs_at_once_have_their_own_sums_and_spans() {
    let recording = Recorder::start();
    let run = |name: &'static str, tokens: i64| {
        let replies = [costs(wants("look", "{}"), tokens), costs(say(name), tokens)];
        let look = tool("look", &[], |_| "seen".to_owned());
        let agent = agent(name, &FakeClient::new(replies), Some(look));
        let telemetry = telemetry(&recording, "false");
        async move { in_time(agent.run("hi").value(telemetry)).await.unwrap() }
    };
    tokio::join!(run("one", 1), run("two", 20), run("three", 300));
    for (name, sum) in [("one", "2"), ("two", "40"), ("three", "600")] {
        let run = recording.span(&format!("invoke_agent {name}"));
        assert!(run.is_first());
        assert_eq!(tokens(&run), [Some(sum.to_owned()), Some(sum.to_owned())]);
        let inside = recording.spans();
        let inside = inside.iter().filter(|span| span.is_in(&run));
        assert_eq!(inside.count(), 3, "two requests and one tool");
    }
}

/// The spans of the run are active only while it works, not while the reader does something else.
#[tokio::test]
async fn a_span_of_the_reader_is_not_inside_of_the_run() {
    let recording = Recorder::start();
    let agent = agent("streams", &FakeClient::new([say("some words")]), None);
    let run = agent.run("hi").value(telemetry(&recording, "false"));
    let mut stream = run.stream();
    let mut parts = 0;
    while let Some(update) = in_time(stream.next()).await {
        update.unwrap();
        parts += 1;
        assert!(tracing::Span::current().is_none());
        tracing::info_span!("reader").in_scope(|| {});
    }
    assert!(parts > 0);
    drop(stream);
    let mut spans = recording.spans();
    spans.retain(|span| span.name == "reader");
    assert_eq!(spans.len(), parts);
    assert!(spans.iter().all(SpanRecord::is_first));
}

/// The whole tree with its events, log lines and measurements.
#[tokio::test]
async fn no_private_text_leaves_a_run_without_the_switch() {
    const SECRETS: [&str; 4] = ["my-question", "my-argument", "my-failure", "my-answer"];
    for (switch, is_told) in [("false", false), ("true", true)] {
        let recording = Recorder::start();
        let replies = [
            wants("breaks", r#"{"key": "my-argument"}"#),
            say("my-answer"),
        ];
        let breaks = failing_tool("breaks", "my-failure");
        let agent = agent("careful", &FakeClient::new(replies), Some(breaks));
        let run = agent
            .run("my-question")
            .value(telemetry(&recording, switch));
        in_time(run).await.unwrap();
        let everything = recording.everything();
        for secret in SECRETS {
            assert_eq!(everything.contains(secret), is_told, "{secret}, {switch}");
        }
    }
}
