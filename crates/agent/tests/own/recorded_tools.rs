//! The tools that the model saw, in the answer.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    ContinuationToken, FunctionCall, JsonMap, OperationState, Result, TOOL_DEFINITIONS,
};
use agent_framework_core::{
    Agent, AgentExt, BoxFuture, ChatContext, MiddlewareSet, RecordTools, Session, Tool, ToolSource,
    Values, from_fn,
};
use agent_framework_testkit::{FakeClient, answer, in_time, say, tool};
use futures_util::StreamExt;

fn named(name: &str) -> Tool {
    tool(name, &[], |_| "ok".to_owned())
}

fn names(properties: &JsonMap) -> Option<Vec<&str>> {
    let definitions = properties.get(TOOL_DEFINITIONS)?.as_object()?;
    Some(definitions.keys().map(String::as_str).collect())
}

#[tokio::test]
async fn only_a_run_that_is_asked_writes_them() {
    let call = |name: &str| {
        answer(vec![
            FunctionCall::new("c1", name, r#"{"task": "x"}"#).into(),
        ])
    };
    let inner = FakeClient::new([say("inner")]);
    let inner = ChatAgent::builder(inner).name("inner").tools(named("deep"));
    let (inner, seen) = (inner.build().unwrap(), std::sync::Arc::default());
    let copy: std::sync::Arc<std::sync::Mutex<Vec<bool>>> = std::sync::Arc::clone(&seen);
    let inner = inner.as_tool().on_update(move |update, _| {
        let properties = update.additional_properties.unwrap_or_default();
        copy.lock().unwrap().push(names(&properties).is_some());
        std::future::ready(())
    });
    let client = FakeClient::new([call("inner"), say("one"), say("two")]);
    // The middleware is inside of the one of the agent, and the record sees what it did.
    let hide = from_fn(|context: &mut ChatContext, next| {
        Box::pin(async move {
            context
                .request
                .options
                .tools
                .retain(|tool| tool.name() != "hidden");
            next.run(context).await
        })
    });
    let agent = ChatAgent::builder(client)
        .tools([inner.build().unwrap(), named("hidden")])
        .middleware(MiddlewareSet::new().with_chat(hide))
        .build()
        .unwrap();
    let asked = in_time(agent.run("a").value(RecordTools)).await.unwrap();
    assert_eq!(names(&asked.additional_properties), Some(vec!["inner"]));
    assert!(!seen.lock().unwrap().is_empty());
    assert!(
        !seen.lock().unwrap().contains(&true),
        "the inner agent was not asked"
    );
    let plain = in_time(agent.run("a")).await.unwrap();
    assert_eq!(names(&plain.additional_properties), None);
}

#[tokio::test]
async fn an_agent_without_tools_says_that_there_were_none() {
    let agent = ChatAgent::builder(FakeClient::default()).record_tools(true);
    let agent = agent.build().unwrap();
    let mut stream = agent.run("a").stream();
    let mut last = None;
    while let Some(update) = in_time(stream.next()).await {
        last = Some(update.unwrap());
    }
    let last = last.unwrap().additional_properties.unwrap();
    assert_eq!(names(&last), Some(vec![]));
    let answer = stream.finish().await.unwrap();
    assert_eq!(names(&answer.additional_properties), Some(vec![]));
    assert_eq!(answer.text(), "test response - a");
}

#[tokio::test]
async fn the_last_update_keeps_the_token_and_the_state_of_a_background_answer() {
    let mut reply = say("");
    reply.continuation_token = Some(ContinuationToken(JsonMap::new()));
    reply.operation_state = Some(OperationState::InProgress);
    let agent = ChatAgent::builder(FakeClient::new([reply])).record_tools(true);
    let mut stream = agent.build().unwrap().run("a").stream();
    let mut last = None;
    while let Some(update) = in_time(stream.next()).await {
        last = Some(update.unwrap());
    }
    let last = last.unwrap();
    assert!(last.continuation_token.is_some());
    assert_eq!(last.operation_state, Some(OperationState::InProgress));
}

struct Source;

impl ToolSource for Source {
    fn tools<'a>(
        &'a self,
        _: &'a Values,
        _: Option<&'a Session>,
    ) -> BoxFuture<'a, Result<Vec<Tool>>> {
        Box::pin(std::future::ready(Ok(self.known_tools())))
    }

    fn known_tools(&self) -> Vec<Tool> {
        vec![named("remote")]
    }
}

#[test]
fn an_agent_names_its_tools_without_a_run() {
    let agent = ChatAgent::builder(FakeClient::default()).tools(named("own"));
    let agent = agent.tool_source(Source).build().unwrap();
    let tools = agent.tools();
    let names: Vec<_> = tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["own", "remote"]);
}
