//! A tool needs a consent, and the service keeps the conversation. The service gets the results before the caller sees the request.

use agent_framework_core::types::{
    ChatResponse, Content, ContentKind, ContinuationToken, Error, ErrorKind, JsonMap, Message, Role,
};
use agent_framework_core::{ChatRequest, Session, Tool, ToolChoice, ToolError, ToolMode};
use agent_framework_testkit::{
    FakeClient, Play, Reply, answer, contents, options, results, say, tool,
};
use serde_json::json;

use super::{empty_call, with_conversation};

const LINK: &str = "https://consent.example.com/authorize";

fn consent_tool() -> Tool {
    let schema = json!({"type": "object"});
    Tool::with_schema("consent_tool", "", schema, async |_: JsonMap, _| {
        Err::<String, _>(ToolError::NeedsInput(vec![Content::consent_request(LINK)]))
    })
}

fn completed_tool() -> Tool {
    tool("completed_tool", &[], |_| "preserved-result".to_owned())
}

/// A call that has an id of its own, as a service gives it.
fn call_with_id(call_id: &str, name: &str) -> Content {
    let mut call = empty_call(call_id, name);
    call.as_function_call_mut().unwrap().id = Some(format!("occurrence-{call_id}"));
    call
}

fn is_consent(content: &Content) -> bool {
    matches!(content.kind, ContentKind::ConsentRequest(_))
}

fn mode(request: &ChatRequest) -> Option<ToolMode> {
    let choice = request.options.tool_choice.as_ref();
    choice.map(ToolChoice::mode)
}

/// The results in a request: their type and their `call_id`.
fn submitted(request: &ChatRequest) -> Vec<(&str, &str)> {
    let contents = request.messages.visible().flat_map(|m| &m.contents);
    contents
        .filter_map(|content| match &content.kind {
            ContentKind::FunctionResult(result) => Some(("function", result.call_id.as_str())),
            ContentKind::ComputerResult(result) => Some(("computer", result.call_id.as_str())),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn test_oauth_consent_is_not_settled_beside_pending_host_or_computer_call() {
    let ways = [("host", false), ("computer", false), ("computer", true)];
    for (kind, has_session) in ways {
        for is_streamed in [false, true] {
            pending_call_holds_the_batch(kind, has_session, is_streamed).await;
        }
    }
}

/// The answer has the call that waits, the results of the others, and the request for the consent. It gives the results.
fn check_pause(response: &ChatResponse) -> Vec<Content> {
    let all = contents(&response.messages);
    let waiting: Vec<&str> = all
        .iter()
        .filter(|content| content.user_input_request)
        .filter_map(|content| match &content.kind {
            ContentKind::FunctionCall(call) => Some(call.call_id.as_str()),
            ContentKind::ComputerCall(call) => Some(call.call_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(waiting, ["pending"]);
    let made: Vec<Content> = all
        .iter()
        .copied()
        .filter(|content| content.as_function_result().is_some())
        .cloned()
        .collect();
    let ids: Vec<_> = made
        .iter()
        .filter_map(|content| content.as_function_result()?.id.as_deref())
        .collect();
    assert_eq!(ids, ["occurrence-completed", "occurrence-consent"]);
    let texts = results(&response.messages);
    assert_eq!(texts[0], ("completed", "preserved-result"));
    assert_eq!(texts[1].0, "consent");
    assert!(texts[1].1.contains("OAuth consent is required"));
    assert!(!texts[1].1.contains(LINK));
    let count = all.iter().filter(|content| is_consent(content)).count();
    assert_eq!(count, 1);
    made
}

async fn pending_call_holds_the_batch(kind: &str, has_session: bool, is_streamed: bool) {
    let host = Tool::declaration("host_tool", "Handled by the caller", json!({}));
    let (completed, consent) = (completed_tool(), consent_tool());
    let pending = if kind == "host" {
        call_with_id("pending", "host_tool")
    } else {
        let actions = vec![json!({"type": "screenshot"})];
        Content::computer_call("computer-item", "pending", actions).unwrap()
    };
    let reply = answer(vec![
        pending,
        call_with_id("completed", "completed_tool"),
        call_with_id("consent", "consent_tool"),
    ]);
    let client = FakeClient::new([with_conversation(reply, "service-calls"), say("done")]);
    let session = Session::new();
    let play = |options| {
        let play = Play::new(&client, options);
        if has_session {
            play.session(&session)
        } else {
            play
        }
    };
    let mut options = options(&[host, completed.clone(), consent.clone()]);
    let played = play(options.clone()).run(is_streamed).await;

    assert_eq!(client.calls(), 1, "nothing is settled while a call waits");
    assert_eq!((completed.call_count(), consent.call_count()), (1, 1));
    let response = played.response();
    let made = check_pause(response);
    assert_eq!(response.conversation_id.as_deref(), Some("service-calls"));
    if is_streamed {
        let shown = played.contents().filter_map(Content::as_function_result);
        let shown: Vec<_> = shown.map(|result| result.call_id.as_str()).collect();
        assert_eq!(shown, ["completed", "consent"]);
        assert_eq!(played.contents().filter(|c| is_consent(c)).count(), 1);
        let mut ids = played
            .updates
            .iter()
            .filter_map(|u| u.conversation_id.as_ref());
        assert!(ids.all(|id| id == "service-calls"));
    }
    if has_session {
        assert_eq!(session.service_id(), Some(json!("service-calls")));
    }

    // The caller sends its own result together with the results that it got.
    options.conversation_id = Some("service-calls".to_owned());
    let own = if kind == "host" {
        Content::function_result("pending", "host-result")
    } else {
        let screen = Content::data(b"png", "image/png");
        Content::computer_result("pending", Some(screen)).unwrap()
    };
    let resume = std::iter::once(own).chain(made);
    let resume = Message::tool(resume.collect());
    let played = play(options).messages(vec![resume]).run(is_streamed).await;
    let last = played.response().messages.last().unwrap();
    assert_eq!(last.text(), "done");
    let requests = client.requests();
    assert_eq!(requests.len(), 2);
    assert_ne!(mode(&requests[1]), Some(ToolMode::None));
    let expected = [
        (
            if kind == "host" {
                "function"
            } else {
                "computer"
            },
            "pending",
        ),
        ("function", "completed"),
        ("function", "consent"),
    ];
    assert_eq!(submitted(&requests[1]), expected);
    assert_eq!((completed.call_count(), consent.call_count()), (1, 1));
}

#[tokio::test]
async fn test_oauth_consent_settles_beside_service_issued_approval_request() {
    for is_streamed in [false, true] {
        let mut hosted = empty_call("service-approval", "hosted_search");
        hosted.as_function_call_mut().unwrap().hosted = true;
        let calls = answer(vec![
            Content::approval_request("service-approval", hosted),
            empty_call("completed", "completed_tool"),
            empty_call("consent", "consent_tool"),
        ]);
        let mut settled = with_conversation(say("hidden settlement reply"), "resp_settled");
        settled.response_id = Some("resp_settled".to_owned());
        let client = FakeClient::new([with_conversation(calls, "resp_calls"), settled]);
        let session = Session::new();
        let play = Play::new(&client, options(&[completed_tool(), consent_tool()]));
        let played = play.session(&session).run(is_streamed).await;

        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(mode(&requests[1]), Some(ToolMode::None));
        assert_eq!(
            submitted(&requests[1]),
            [("function", "completed"), ("function", "consent")]
        );
        assert_eq!(requests[1].messages.visible().count(), 1);
        let response = played.response();
        let all = contents(&response.messages);
        let approvals: Vec<_> = all
            .iter()
            .filter_map(|content| Some(content.as_approval_request()?.id.as_str()))
            .collect();
        assert_eq!(approvals, ["service-approval"]);
        assert_eq!(all.iter().filter(|c| is_consent(c)).count(), 1);
        assert_eq!(response.conversation_id.as_deref(), Some("resp_settled"));
        assert_eq!(session.service_id(), Some(json!("resp_settled")));
    }
}

#[tokio::test]
async fn test_oauth_consent_settlement_failure_withholds_user_input() {
    let accepted = |contents: Vec<Content>| {
        let messages = if contents.is_empty() {
            Vec::new()
        } else {
            vec![Message::new(Role::ASSISTANT, contents)]
        };
        with_conversation(ChatResponse::new(messages), "resp_accepted")
    };
    let mut unfinished = accepted(Vec::new());
    unfinished.continuation_token = Some(ContinuationToken::default());
    let calls_again = accepted(vec![empty_call("new-call", "consent_tool")]);
    let refused = Error::new(ErrorKind::ChatClient, "settlement refused");
    let outcomes: [(&str, Reply, &str); 4] = [
        ("failure", refused.into(), "resp_calls"),
        (
            "cancellation",
            Error::new(ErrorKind::Cancelled, "stop").into(),
            "resp_calls",
        ),
        ("unexpected call", calls_again.into(), "resp_accepted"),
        ("unfinished", unfinished.into(), "resp_accepted"),
    ];
    for (name, reply, conversation) in outcomes {
        for is_streamed in [false, true] {
            let call = answer(vec![empty_call("consent", "consent_tool")]);
            let client = FakeClient::new([with_conversation(call, "resp_calls")]);
            let client = client.then(reply.clone());
            let tool = consent_tool();
            let session = Session::new();
            let play = Play::new(&client, options(std::slice::from_ref(&tool)));
            let played = play.session(&session).run(is_streamed).await;
            let error = played.end.as_ref().map(|_| ()).unwrap_err();
            assert_eq!(
                (error.kind() == ErrorKind::Cancelled),
                name == "cancellation",
                "{name}"
            );
            assert_eq!((client.calls(), tool.call_count()), (2, 1), "{name}");
            assert!(!played.contents().any(is_consent), "{name}");
            assert_eq!(session.service_id(), Some(json!(conversation)), "{name}");
        }
    }
}
