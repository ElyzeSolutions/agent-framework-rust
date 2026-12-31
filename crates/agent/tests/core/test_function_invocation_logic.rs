//! Tests of the tool loop that need a whole agent.

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, JsonMap};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatOptions, ContextProvider, History, HistoryStore, Session, Tool,
    ToolChoice, ToolError, Turn,
};
use agent_framework_testkit::{
    FakeClient, Reply, answer, contents, in_time, saved_history, tool, update,
};
use futures_util::StreamExt;
use serde_json::json;

use crate::support::{assistant, play};

const LINK: &str = "https://consent.example.com/authorize";

#[tokio::test]
async fn test_invalidated_response_is_not_persisted() {
    for is_streamed in [false, true] {
        let local = tool("local_tool", &[], |_| "result".to_owned());
        let session = Session::new();
        let seed = assistant("existing history");
        let store = SessionHistory::new();
        store
            .save(&session, std::slice::from_ref(&seed))
            .await
            .unwrap();
        let mut wrong = update(vec![Content::function_call(
            "invalid-call",
            "local_tool",
            "{}",
        )]);
        wrong.conversation_id = Some("invalid-session".to_owned());
        let updates = if is_streamed { vec![wrong] } else { Vec::new() };
        let text = "provider invalidated partial response output";
        let invalidated = Error::new(ErrorKind::ResponseInvalidated, text);
        let client = FakeClient::new([Reply::Broken(updates, invalidated)]);
        let agent = ChatAgent::builder(client)
            .tools(local.clone())
            .provider(History::new(store))
            .save_each_call(true);
        let agent = agent.build().unwrap();
        let run = agent.run("run").session(&session);
        let error = if is_streamed {
            let mut stream = run.stream();
            let error = loop {
                match in_time(stream.next()).await {
                    Some(Ok(_)) => {}
                    Some(Err(error)) => break error,
                    None => panic!("the stream has no error"),
                }
            };
            // The end says the same.
            assert!(in_time(stream.finish()).await.unwrap_err().is_same(&error));
            error
        } else {
            in_time(run).await.unwrap_err()
        };
        assert_eq!(
            (error.kind(), error.message()),
            (ErrorKind::ResponseInvalidated, text)
        );
        assert_eq!(local.call_count(), 0);
        assert_eq!(saved_history(&session), [seed]);
        assert_eq!(session.service_id(), None);
    }
}

#[tokio::test]
async fn test_max_iterations_thread_integrity_with_agent() {
    let shot = tool("browser_snapshot", &["url"], |values| {
        format!("Screenshot of {}", values["url"])
    });
    let call = |call_id, url| {
        let arguments = json!({"url": url}).to_string();
        answer(vec![Content::function_call(
            call_id,
            "browser_snapshot",
            arguments,
        )])
    };
    let client = FakeClient::new([
        call("call_abc", "https://example.com"),
        call("call_xyz", "https://test.com"),
    ]);
    let agent = ChatAgent::builder(client)
        .name("test-agent")
        .tools(shot)
        .tool_loop(|config| config.limits.model_calls = 2);
    let agent = agent.build().unwrap();
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::AUTO),
        ..ChatOptions::default()
    };
    let answer = in_time(agent.run("Take screenshots").options(options)).await;
    let answer = answer.unwrap();
    let contents = contents(&answer.messages);
    let calls = contents.iter().filter_map(|one| one.as_function_call());
    let calls: Vec<_> = calls.map(|call| &call.call_id).collect();
    let results = contents.iter().filter_map(|one| one.as_function_result());
    let results: Vec<_> = results.map(|result| &result.call_id).collect();
    assert_ne!(calls.len(), 0);
    assert_eq!(calls, results);
}

/// A provider that does nothing. The agent makes a session of its own for it.
struct Nothing;

impl ContextProvider for Nothing {
    fn id(&self) -> &'static str {
        "test-provider"
    }

    fn before_run<'a>(
        &'a self,
        _: &'a mut Turn,
    ) -> BoxFuture<'a, agent_framework_core::types::Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn test_agent_run_without_session_returns_oauth_consent_beside_host_call() {
    for (is_streamed, has_provider) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let schema = json!({"type": "object"});
        let consent = Tool::with_schema("consent_tool", "", schema.clone(), |_: JsonMap, _| {
            let parts = vec![Content::consent_request(LINK)];
            std::future::ready(Err::<String, _>(ToolError::NeedsInput(parts)))
        });
        let host = Tool::declaration("host_tool", "Handled by the caller", schema);
        let mut calls = answer(vec![
            Content::function_call("host", "host_tool", "{}"),
            Content::function_call("consent", "consent_tool", "{}"),
        ]);
        calls.conversation_id = Some("service-calls".to_owned());
        let client = FakeClient::new([calls]);
        let mut agent = ChatAgent::builder(client.clone()).tools([host, consent]);
        if has_provider {
            agent = agent.provider(Nothing);
        }
        let agent = agent.build().unwrap();
        let answer = play(agent.run("Run the tools."), is_streamed).await;
        let answer = answer.unwrap();
        assert_eq!(client.calls(), 1);
        let contents = contents(&answer.messages);
        let open = contents.iter().filter(|one| one.user_input_request);
        let open: Vec<_> = open
            .filter_map(|one| Some(one.as_function_call()?.call_id.as_str()))
            .collect();
        assert_eq!(open, ["host"]);
        let results = contents.iter().filter_map(|one| one.as_function_result());
        let results: Vec<_> = results.map(|result| result.call_id.as_str()).collect();
        assert_eq!(results, ["consent"]);
        let links = contents.iter().filter_map(|one| match &one.kind {
            ContentKind::ConsentRequest(request) => Some(request.consent_link.as_str()),
            _ => None,
        });
        assert_eq!(links.collect::<Vec<_>>(), [LINK]);
    }
}
