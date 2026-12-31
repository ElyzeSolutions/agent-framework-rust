//! What a run gives when it goes on after a decision.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{
    MiddlewareSet, Session, Tool, ToolCall, ToolContext, ToolError, from_fn, keys,
};
use agent_framework_testkit::{
    BROKE_OUT, FakeAgent, FakeClient, Play, Played, answer, failing_tool, options, say,
};
use serde_json::{Value, json};

use super::super::empty_call;
use super::{DONE, REFUSED, asked, guarded, is_idle, no, seen, shape, shown, turn, user, yes};

/// A tool that asks a person for these consents.
fn consent_tool(name: &str, links: &'static [&'static str]) -> Tool {
    let run = move |_: Value, _: ToolContext| {
        let consents = links.iter().map(|link| Content::consent_request(*link));
        std::future::ready(Err::<String, _>(ToolError::NeedsInput(consents.collect())))
    };
    Tool::with_schema(name, "", json!({"type": "object"}), run).needs_approval()
}

/// A first run that asks for approvals, and the messages with a yes for all of them.
async fn first_run(
    client: &FakeClient,
    tools: &[Tool],
    session: &Session,
    is_streamed: bool,
) -> Vec<Message> {
    let first = turn(
        client,
        tools,
        session,
        vec![Message::user("run")],
        is_streamed,
    )
    .await;
    let requests = asked(&first.response().messages);
    vec![user(requests.iter().map(yes).collect())]
}

/// The counters stay in the session while a request waits. This one is for a tool of the service.
pub(super) fn keep_counters(session: &Session) {
    let hosted = super::hosted_call("hosted", "search", json!({}), "server");
    let hosted = Content::approval_request("hosted", hosted).to_json();
    let add = |state: &mut Value| {
        let pending = state["pending_approval_requests"].as_array_mut();
        pending.unwrap().push(json!(hosted));
    };
    session.update(keys::APPROVALS, add).unwrap();
    session.set(keys::BUDGET, json!({}));
}

pub(super) fn counted_calls(session: &Session) -> i64 {
    let budget: Value = session.get(keys::BUDGET).unwrap().unwrap();
    budget["total_function_calls"].as_i64().unwrap()
}

fn consents(played: &Played) -> Vec<&str> {
    let messages = played.response().messages.iter();
    let contents = messages.flat_map(|message| &message.contents);
    let consents = contents.filter(|content| content.user_input_request);
    consents
        .map(|content| match &content.kind {
            agent_framework_core::types::ContentKind::ConsentRequest(consent) => {
                consent.consent_link.as_str()
            }
            _ => "",
        })
        .collect()
}

#[tokio::test]
async fn test_streaming_approval_resume_yields_terminal_result_before_model_text() {
    for is_approved in [true, false] {
        let (tool, calls) = guarded("guarded_stream_tool");
        let tools = [tool];
        let call = empty_call("call_stream_approval", "guarded_stream_tool");
        let client = FakeClient::new([answer(vec![call]), say(DONE)]);
        let session = Session::new();
        let first = turn(&client, &tools, &session, vec![Message::user("run")], true).await;
        let request = asked(&first.response().messages).remove(0);
        let decision = if is_approved {
            yes(&request)
        } else {
            no(&request)
        };
        let input = vec![user(vec![decision])];
        let resumed = turn(&client, &tools, &session, input, true).await;
        let expected = [["function_result"], ["text"]];
        assert_eq!(shown(&resumed), expected);
        assert_eq!(shape(&resumed.response().messages), expected);
        let result = resumed.updates[0].contents[0].as_function_result().unwrap();
        assert_eq!(result.call_id, "call_stream_approval");
        let text = if is_approved {
            "guarded_stream_tool result"
        } else {
            REFUSED
        };
        assert_eq!(result.text(), text);
        assert_eq!(seen(&calls).len(), usize::from(is_approved));
    }
}

/// Ends the run in place of the tool.
fn stop() -> MiddlewareSet {
    let stop = from_fn(|call: &mut ToolCall, _| {
        Box::pin(async move {
            call.output = Some(vec![Content::text("terminated by middleware")]);
            Err(ToolError::EndRun(None))
        })
    });
    MiddlewareSet::new().with_tool(stop)
}

/// A call that middleware ended counts.
async fn counted_with_stop(is_streamed: bool) -> i64 {
    let tools = [guarded("tool").0];
    let client = FakeClient::new([answer(vec![empty_call("call", "tool")])]);
    let session = Session::new();
    let input = first_run(&client, &tools, &session, is_streamed).await;
    keep_counters(&session);
    let play = Play::new(&client, options(&tools)).session(&session);
    let play = play.messages(input).middleware(stop());
    assert!(play.run(is_streamed).await.end.is_ok());
    counted_calls(&session)
}

#[tokio::test]
async fn test_approval_resume_honors_middleware_termination() {
    for is_streamed in [false, true] {
        let (tool, calls) = guarded("guarded_termination_tool");
        let tools = [tool];
        let call = empty_call("call_termination", "guarded_termination_tool");
        let client = FakeClient::new([answer(vec![call]), say("unexpected model call")]);
        let session = Session::new();
        let input = first_run(&client, &tools, &session, is_streamed).await;
        let play = Play::new(&client, options(&tools)).session(&session);
        let play = play.messages(input).middleware(stop());
        let resumed = play.run(is_streamed).await;
        assert_eq!(client.calls(), 1);
        assert_eq!(shape(&resumed.response().messages), [["function_result"]]);
        if is_streamed {
            assert_eq!(shown(&resumed), [["function_result"]]);
        }
        let result = resumed.response().messages[0].contents[0].as_function_result();
        assert_eq!(result.unwrap().text(), "terminated by middleware");
        assert!(is_idle(&calls));
        assert_eq!(counted_with_stop(is_streamed).await, 1);
    }
}

#[tokio::test]
async fn test_approval_resume_user_input_counts_toward_function_call_budget() {
    let links = &[
        "https://example.com/consent-1",
        "https://example.com/consent-2",
    ];
    for is_streamed in [false, true] {
        let tools = [
            consent_tool("guarded_input_tool", links),
            guarded("other").0,
        ];
        let call = empty_call("call_user_input_budget", "guarded_input_tool");
        let client = FakeClient::new([answer(vec![call]), say("unexpected model call")]);
        let session = Session::new();
        let input = first_run(&client, &tools, &session, is_streamed).await;
        keep_counters(&session);
        let resumed = turn(&client, &tools, &session, input, is_streamed).await;
        assert_eq!(client.calls(), 1);
        assert_eq!(tools[0].call_count(), 1);
        assert_eq!(counted_calls(&session), 1);
        let consents = consents(&resumed);
        assert_eq!(consents[..2], links[..]);
    }
}

#[tokio::test]
async fn test_approval_resume_separates_terminal_results_from_follow_up_requests() {
    for is_streamed in [false, true] {
        let (completed, calls) = guarded("completed_tool");
        let paused = consent_tool("paused_tool", &["https://example.com/consent"]);
        let tools = [completed, paused];
        let batch = vec![
            empty_call("call_completed", "completed_tool"),
            empty_call("call_paused", "paused_tool"),
        ];
        let client = FakeClient::new([answer(batch), say("unexpected model call")]);
        let session = Session::new();
        let input = first_run(&client, &tools, &session, is_streamed).await;
        let resumed = turn(&client, &tools, &session, input, is_streamed).await;
        assert_eq!(client.calls(), 1);
        let response = resumed.response();
        let expected = [
            vec!["function_result", "function_result"],
            vec!["oauth_consent_request"],
        ];
        assert_eq!(shape(&response.messages), expected);
        let roles: Vec<_> = response
            .messages
            .iter()
            .map(|message| message.role.clone())
            .collect();
        assert_eq!(roles, [Role::TOOL, Role::ASSISTANT]);
        if is_streamed {
            assert_eq!(shown(&resumed), expected);
        }
        let results = super::outcome(response);
        assert_eq!(
            (results[0].0, results[1].0),
            ("call_completed", "call_paused")
        );
        assert_eq!((seen(&calls).len(), tools[1].call_count()), (1, 1));
    }
}

#[tokio::test]
async fn test_approval_resume_error_limit_forces_final_no_tool_response() {
    for is_streamed in [false, true] {
        let tool = failing_tool("guarded_error_tool", "approval failure").needs_approval();
        let tools = [tool];
        let call = empty_call("call_error", "guarded_error_tool");
        let client = FakeClient::new([answer(vec![call]), say("unused")]);
        let session = Session::new();
        let input = first_run(&client, &tools, &session, is_streamed).await;
        let play = Play::new(&client, options(&tools))
            .session(&session)
            .messages(input);
        let play = play.config(|config| config.limits.failed_batches = 1);
        let resumed = play.run(is_streamed).await;
        let response = resumed.response();
        assert_eq!((tools[0].call_count(), client.calls()), (1, 2));
        let expected = [["function_result"], ["text"]];
        assert_eq!(shape(&response.messages), expected);
        if is_streamed {
            assert_eq!(shown(&resumed), expected);
        }
        let result = response.messages[0].contents[0]
            .as_function_result()
            .unwrap();
        assert_eq!(result.exception.as_deref(), Some("approval failure"));
        assert_eq!(response.text(), BROKE_OUT);
    }
}

#[tokio::test]
async fn test_second_generation_tools_preserve_middleware_on_approval_resume() {
    for (is_approved, is_streamed) in [(false, false), (false, true), (true, false), (true, true)] {
        let loader = |name: &str, next: Tool, text: &'static str| {
            let run = move |_: Value, context: ToolContext| {
                context.tools.add(std::slice::from_ref(&next)).unwrap();
                std::future::ready(text)
            };
            Tool::with_schema(name, "", json!({"type": "object"}), run)
        };
        let (target, calls) = guarded("guarded_tool");
        let second = loader("second_loader", target.clone(), "target loaded");
        let first = loader("first_loader", second, "second loader loaded");
        let log: Arc<Mutex<Vec<String>>> = Arc::default();
        let names = Arc::clone(&log);
        let watch = from_fn(move |call: &mut ToolCall, next| {
            names.lock().unwrap().push(call.tool().name().to_owned());
            Box::pin(async move { next.run(call).await })
        });
        let middleware = MiddlewareSet::new().with_tool(watch);
        let client = FakeClient::new([
            answer(vec![empty_call("1", "first_loader")]),
            answer(vec![empty_call("2", "second_loader")]),
            answer(vec![empty_call("3", "guarded_tool")]),
            say(DONE),
        ]);
        let agent = FakeAgent::new(&client, std::slice::from_ref(&first));
        let agent = agent.middleware(middleware.clone());
        let session = Session::new();
        let first_run = agent
            .play("Load guarded tool.", &session, is_streamed)
            .await;
        assert!(
            !first_run
                .kinds()
                .contains(&vec!["function_result", "function_approval_request"])
        );
        let mut requests = first_run.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(*log.lock().unwrap(), ["first_loader", "second_loader"]);
        assert!(is_idle(&calls));

        // The next run gets the tool from its caller.
        let agent = FakeAgent::new(&client, &[first, target]);
        let agent = agent.middleware(middleware);
        let request = requests.remove(0);
        let decision = if is_approved {
            yes(&request)
        } else {
            no(&request)
        };
        let last = agent
            .play(vec![user(vec![decision])], &session, is_streamed)
            .await;
        let text = if is_approved {
            "guarded_tool result"
        } else {
            REFUSED
        };
        let messages = &last.response().messages;
        assert_eq!(agent_framework_testkit::results(messages), [("3", text)]);
        assert_eq!(messages.last().unwrap().text(), DONE);
        let updates = last.updates.iter().flat_map(|update| &update.contents);
        let shown = updates.filter_map(Content::as_function_result);
        assert_eq!(shown.count(), usize::from(is_streamed));
        assert_eq!(seen(&calls).len(), usize::from(is_approved));
        let names = log.lock().unwrap();
        assert_eq!(names[2..], vec!["guarded_tool"; usize::from(is_approved)]);
    }
}
