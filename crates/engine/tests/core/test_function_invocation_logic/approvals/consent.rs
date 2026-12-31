//! A tool needs a consent, after an approval or beside a call of the host. All results of the batch stay together.

use std::num::NonZero;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, ContentKind, JsonMap, Message};
use agent_framework_core::{
    ChatOptions, MiddlewareSet, Session, Tool, ToolCall, ToolChoice, ToolContext, ToolError,
    ToolMode, from_fn,
};
use agent_framework_testkit::{
    FakeClient, Play, Played, answer, contents, kinds, options, restored, results, say,
};
use serde_json::json;

use super::super::{empty_call, with_conversation};
use super::{asked, for_host, host_tool, local_call, user, yes};

const LINK: &str = "https://consent.example.com/authorize";
const LATER: &str = "https://consent.example.com/later";

/// What a tool does.
type End = Result<&'static str, ToolError>;

fn needs(link: &str) -> End {
    Err(ToolError::NeedsInput(vec![Content::consent_request(link)]))
}

/// The names of the tools that ran.
type Log = Arc<Mutex<Vec<String>>>;

/// A tool that writes its name into the log.
fn logs(name: &str, log: &Log, end: impl Fn() -> End + Send + Sync + 'static) -> Tool {
    let (log, own) = (Arc::clone(log), name.to_owned());
    let run = move |_: JsonMap, _: ToolContext| {
        log.lock().unwrap().push(own.clone());
        std::future::ready(end())
    };
    Tool::with_schema(name, "", json!({"type": "object"}), run)
}

fn links(messages: &[Message]) -> Vec<&str> {
    let contents = contents(messages).into_iter();
    let links = contents.filter_map(|content| match &content.kind {
        ContentKind::ConsentRequest(request) => Some(request.consent_link.as_str()),
        _ => None,
    });
    links.collect()
}

/// The errors of all results.
fn exceptions(messages: &[Message]) -> Vec<Option<&str>> {
    let contents = contents(messages).into_iter();
    let results = contents.filter_map(Content::as_function_result);
    results.map(|result| result.exception.as_deref()).collect()
}

/// A run, and after its approval requests a second run that says yes to all of them. `text` comes before the answers.
async fn approved(
    play: impl Fn(Option<Vec<Message>>) -> Play,
    with_approval: bool,
    text: &str,
    is_streamed: bool,
) -> Played {
    let first = play(None).run(is_streamed).await;
    if !with_approval {
        return first;
    }
    let requests = asked(&first.response().messages);
    assert_ne!(requests.len(), 0);
    let text = (!text.is_empty()).then(|| Content::text(text));
    let answers = text.into_iter().chain(requests.iter().map(yes)).collect();
    play(Some(vec![user(answers)])).run(is_streamed).await
}

fn with_rule(tools: [Tool; 2], with_approval: bool) -> [Tool; 2] {
    tools.map(|tool| {
        if with_approval {
            tool.needs_approval()
        } else {
            tool
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Later {
    Result,
    Consent,
    Error,
}

#[tokio::test]
async fn test_oauth_consent_preserves_all_batch_results() {
    for later in [Later::Result, Later::Consent, Later::Error] {
        for with_approval in [false, true] {
            for is_parallel in [false, true] {
                for is_streamed in [false, true] {
                    keeps_all_results(later, with_approval, is_parallel, is_streamed).await;
                }
            }
        }
    }
}

async fn keeps_all_results(
    later: Later,
    with_approval: bool,
    is_parallel: bool,
    is_streamed: bool,
) {
    let names = ["completed", "consent", "later"];
    let log = Log::default();
    let tools = [
        logs("completed", &log, || Ok("completed-result")),
        logs("consent", &log, || needs(LINK)),
        logs("later", &log, move || match later {
            Later::Result => Ok("later-result"),
            Later::Consent => needs(LATER),
            Later::Error => Err(ToolError::message("later tool failed")),
        }),
    ];
    let tools = tools.map(|tool| {
        if with_approval {
            tool.needs_approval()
        } else {
            tool
        }
    });
    let seen = Log::default();
    let middleware = Arc::clone(&seen);
    let watch = from_fn(move |call: &mut ToolCall, next| {
        let name = call.tool().name().to_owned();
        middleware.lock().unwrap().push(name);
        Box::pin(async move { next.run(call).await })
    });
    let middleware = MiddlewareSet::new().with_tool(watch);
    let ids = names.map(|name| format!("occurrence-{name}"));
    let calls = names.iter().zip(&ids);
    let calls = calls.map(|(name, id)| local_call(id, name, name, json!({})));
    let client = FakeClient::new([answer(calls.collect())]);
    let session = Session::new();
    let play = |input: Option<Vec<Message>>| {
        let play = Play::new(&client, options(&tools)).session(&session);
        let play = play.middleware(middleware.clone());
        let play = play.config(|config| config.is_parallel = is_parallel);
        match input {
            Some(input) => {
                // The counters are in the session only while something waits.
                super::resuming::keep_counters(&session);
                play.messages(input)
            }
            None => play,
        }
    };
    let played = approved(play, with_approval, "", is_streamed).await;
    let messages = &played.response().messages;
    assert_eq!(*log.lock().unwrap(), names);
    assert_eq!(*seen.lock().unwrap(), names);
    let found = contents(messages);
    let found = found
        .iter()
        .filter_map(|content| content.as_function_result());
    let found: Vec<_> = found
        .map(|result| (result.call_id.as_str(), result.id.as_deref()))
        .collect();
    let expected: Vec<_> = names.iter().zip(&ids).collect();
    let expected: Vec<_> = expected
        .iter()
        .map(|(name, id)| (**name, Some(id.as_str())))
        .collect();
    assert_eq!(found, expected);
    if is_streamed {
        let shown = played.contents().filter_map(Content::as_function_result);
        let shown: Vec<_> = shown.map(|result| result.call_id.as_str()).collect();
        assert_eq!(shown, names);
    }
    let texts = results(messages);
    assert_eq!(texts[0].1, "completed-result");
    assert!(texts[1].1.contains("OAuth consent is required"));
    match later {
        Later::Result => assert_eq!(texts[2].1, "later-result"),
        Later::Consent => assert!(texts[2].1.contains("OAuth consent is required")),
        Later::Error => assert!(exceptions(messages)[2].is_some()),
    }
    assert!(texts.iter().all(|(_, text)| !text.contains("https://")));
    let mut expected = vec![LINK];
    expected.extend((later == Later::Consent).then_some(LATER));
    assert_eq!(links(messages), expected);
    if with_approval {
        assert_eq!(super::resuming::counted_calls(&session), 3);
    }
}

/// Options for the next run of a conversation that the service keeps.
fn in_conversation(tools: &[Tool], id: &str) -> ChatOptions {
    let mut options = options(tools);
    options.conversation_id = Some(id.to_owned());
    options
}

#[tokio::test]
async fn test_oauth_mixed_pause_retains_partial_input_and_budget() {
    for is_streamed in [false, true] {
        let log = Log::default();
        let tools = [
            logs("completed", &log, || Ok("preserved-result")),
            logs("consent", &log, || needs(LINK)),
            logs("input", &log, || {
                let mut question = Content::text("Supply input.");
                question.user_input_request = true;
                Err(ToolError::NeedsInput(vec![question]))
            }),
        ];
        let ids = ["completed", "consent", "input-1", "input-2"];
        let calls = ids.iter().zip(["completed", "consent", "input", "input"]);
        let calls = calls.map(|(id, name)| local_call(&format!("own-{id}"), id, name, json!({})));
        let calls = with_conversation(answer(calls.collect()), "service-calls");
        let client = FakeClient::new([calls, say("done")]);
        let session = Session::new();
        let play = |options: ChatOptions, session: &Session| {
            let play = Play::new(&client, options).session(session);
            play.config(|config| config.limits.tool_calls = NonZero::new(4))
        };
        let first = play(options(&tools), &session).run(is_streamed).await;
        assert_eq!(links(&first.response().messages), [LINK]);
        let next = in_conversation(&tools, "service-calls");
        let input = |text: &str, id: &str, result: &str| {
            let contents = vec![Content::text(text), Content::function_result(id, result)];
            vec![user(contents)]
        };
        let partial = input("Keep the first instruction.", "input-1", "first-input");
        let play_1 = play(next.clone(), &session).messages(partial);
        assert!(play_1.run(is_streamed).await.end.is_ok());
        assert_eq!(client.calls(), 1);

        let session = restored(&session);
        let rest = input("Keep the last instruction.", "input-2", "last-input");
        let last = play(next, &session).messages(rest).run(is_streamed).await;
        let all = contents(&last.response().messages);
        assert!(!all.iter().any(|content| content.user_input_request));
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let choice = requests[1].options.tool_choice.as_ref();
        assert_eq!(choice.unwrap().mode(), ToolMode::None);
        let sent: Vec<Message> = requests[1].messages.visible().cloned().collect();
        let texts = results(&sent);
        assert_eq!(texts.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ids);
        assert_eq!(texts[0].1, "preserved-result");
        assert_eq!((texts[2].1, texts[3].1), ("first-input", "last-input"));
        for message in &sent {
            let has_result = kinds([message]).contains(&"function_result");
            assert_eq!(has_result, message.role.as_str() == "tool");
        }
        let text: String = sent.iter().map(Message::text).collect();
        assert!(text.contains("the first instruction") && text.contains("the last instruction"));
        assert_eq!(links(&sent).len(), 0);
        assert_eq!(
            *log.lock().unwrap(),
            ["completed", "consent", "input", "input"]
        );
    }
}

fn settlement() -> ChatResponse {
    let mut settled = with_conversation(say("hidden settlement reply"), "resp_settled");
    settled.response_id = Some("resp_settled".to_owned());
    settled
}

#[tokio::test]
async fn test_oauth_consent_with_host_call_and_session_settles_complete_batch_after_host_result() {
    for is_streamed in [false, true] {
        let log = Log::default();
        let tools = [
            host_tool("host_tool"),
            logs("consent", &log, || needs(LINK)),
        ];
        let calls = vec![
            local_call("own-host", "host", "host_tool", json!({})),
            local_call("own-consent", "consent", "consent", json!({})),
        ];
        let calls = with_conversation(answer(calls), "resp_calls");
        let client = FakeClient::new([calls, settlement()]);
        let session = Session::new();
        let play = Play::new(&client, options(&tools)).session(&session);
        let first = play.run(is_streamed).await;
        assert!(log.lock().unwrap().is_empty());
        let host = for_host(local_call("own-host", "host", "host_tool", json!({})));
        let messages = &first.response().messages;
        let pauses = contents(messages);
        let pauses: Vec<_> = pauses
            .iter()
            .filter(|content| content.user_input_request)
            .collect();
        assert_eq!(pauses.len(), 1);
        assert_eq!(pauses[0].as_function_call(), host.as_function_call());
        assert_eq!((results(messages), links(messages)), (vec![], vec![]));

        let session = restored(&session);
        let result = Content::function_result("host", "host-result");
        let play = Play::new(&client, in_conversation(&tools, "resp_calls")).session(&session);
        let play = play.messages(vec![Message::tool(vec![result])]);
        let second = play.run(is_streamed).await;
        assert_eq!(log.lock().unwrap().len(), 1);
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let sent = &requests[1].options;
        assert_eq!(sent.conversation_id.as_deref(), Some("resp_calls"));
        assert_eq!(sent.tool_choice.as_ref().unwrap().mode(), ToolMode::None);
        let sent: Vec<Message> = requests[1].messages.visible().cloned().collect();
        assert_eq!(kinds(&sent), ["function_result", "function_result"]);
        let sent = results(&sent);
        assert_eq!((sent[0], sent[1].0), (("host", "host-result"), "consent"));
        check_settled(&second, &session, is_streamed);
    }
}

/// The caller gets the request for the consent and not the answer that only took the results.
fn check_settled(played: &Played, session: &Session, is_streamed: bool) {
    let response = played.response();
    assert_eq!(links(&response.messages), [LINK]);
    let is_shown = played.kinds().contains(&"oauth_consent_request");
    assert_eq!(is_shown, is_streamed);
    assert_eq!(response.conversation_id.as_deref(), Some("resp_settled"));
    assert_eq!(response.response_id.as_deref(), Some("resp_settled"));
    assert_eq!(session.service_id(), Some(json!("resp_settled")));
    assert!(!response.text().contains("hidden settlement reply"));
}

#[tokio::test]
async fn test_oauth_consent_reconciles_real_results_and_advances_service_history() {
    for (with_approval, is_streamed) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let log = Log::default();
        let tools = with_rule(
            [
                logs("completed", &log, || Ok("preserved-result")),
                logs("consent", &log, || needs(LINK)),
            ],
            with_approval,
        );
        let calls = ["completed", "consent"].map(|name| empty_call(name, name));
        let calls = with_conversation(answer(calls.to_vec()), "resp_calls");
        let client = FakeClient::new([calls, settlement()]);
        let session = Session::new();
        let play = |input: Option<Vec<Message>>| match input {
            None => Play::new(&client, options(&tools)).session(&session),
            Some(input) => {
                assert_eq!(client.calls(), 1);
                assert_eq!(session.service_id(), Some(json!("resp_calls")));
                let options = in_conversation(&tools, "resp_calls");
                let play = Play::new(&client, options).session(&session);
                play.messages(input)
            }
        };
        let text = "Keep this instruction.";
        let played = approved(play, with_approval, text, is_streamed).await;
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let sent = &requests[1].options;
        assert_eq!(sent.conversation_id.as_deref(), Some("resp_calls"));
        assert_eq!(sent.tool_choice.as_ref().unwrap().mode(), ToolMode::None);
        let sent: Vec<Message> = requests[1].messages.visible().cloned().collect();
        let done = results(&sent);
        assert_eq!(done[0], ("completed", "preserved-result"));
        assert_eq!((done[1].0, done.len()), ("consent", 2));
        assert_eq!(links(&sent).len(), 0);
        let texts: String = sent.iter().map(Message::text).collect();
        assert_eq!(texts.contains(text), with_approval);
        assert_eq!(kinds(&sent).len(), if with_approval { 3 } else { 2 });
        check_settled(&played, &session, is_streamed);
    }
}

#[tokio::test]
async fn test_oauth_consent_with_multiple_terminal_results_is_a_tool_failure() {
    for (with_approval, is_streamed) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let log = Log::default();
        let tools = with_rule(
            [
                logs("completed", &log, || Ok("preserved-result")),
                logs("malformed", &log, || {
                    Err(ToolError::NeedsInput(vec![
                        Content::function_result("unbound", "first"),
                        Content::function_result("unbound", "second"),
                        Content::consent_request(LINK),
                    ]))
                }),
            ],
            with_approval,
        );
        let calls = ["completed", "malformed"].map(|name| empty_call(name, name));
        let client = FakeClient::new([
            with_conversation(answer(calls.to_vec()), "service-calls"),
            with_conversation(say("done"), "service-done"),
        ]);
        let session = Session::new();
        let play = |input: Option<Vec<Message>>| match input {
            None => Play::new(&client, options(&tools)).session(&session),
            Some(input) => {
                let options = in_conversation(&tools, "service-calls");
                let play = Play::new(&client, options).session(&session);
                play.messages(input)
            }
        };
        let played = approved(play, with_approval, "", is_streamed).await;
        let response = played.response();
        assert_eq!(response.messages.last().unwrap().text(), "done");
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let choice = requests[1].options.tool_choice.as_ref();
        assert_ne!(choice.map(ToolChoice::mode), Some(ToolMode::None));
        let sent: Vec<Message> = requests[1].messages.visible().cloned().collect();
        let expected = [
            ("completed", "preserved-result"),
            ("malformed", "Error: Function failed."),
        ];
        assert_eq!(results(&sent), expected);
        let error =
            "An OAuth consent interruption must contain at most one terminal function result.";
        assert_eq!(exceptions(&sent), [None, Some(error)]);
        assert_eq!(links(&response.messages).len(), 0);
        assert!(!played.kinds().contains(&"oauth_consent_request"));
    }
}
