//! Which request, decision and result belong together, also when a provider uses a `call_id` again.
//!
//! Python tests its helper functions. Here a run gets the same messages, and the tests look at what ran, what the model got and what
//! still waits.

use agent_framework_core::types::{Content, ContentKind, Message};
use agent_framework_core::{Session, Tool, ToolContext, ToolError};
use agent_framework_engine::LoopAnswer;
use agent_framework_testkit::FakeClient;
use serde_json::{Value, json};

use super::{
    DONE, REFUSED, assistant, exchange, from_tool, hosted_call, is_settled, local_call, no,
    outcome, record, request_for, resume, sent_kinds, shape, user, waiting, yes,
};

/// Texts that an old version could read as "not finished".
const ENDS: [&str; 3] = [
    "done",
    "before [APPROVAL_PENDING] after",
    "[APPROVAL_PENDING]",
];

/// A tool that gives its `text` back. With a `link`, it asks for two consents.
fn tool(name: &str) -> Tool {
    let run = |arguments: Value, _: ToolContext| {
        let text = |key: &str| arguments[key].as_str().map(str::to_owned);
        std::future::ready(match text("link") {
            Some(link) => {
                let consents = (1..=2).map(|i| Content::consent_request(format!("{link}-{i}")));
                Err(ToolError::NeedsInput(consents.collect()))
            }
            None => Ok(text("text").unwrap()),
        })
    };
    Tool::with_schema(name, "", json!({"type": "object"}), run).needs_approval()
}

/// A call, its request and a yes. The tool answers with `text`.
fn round(id: &str, call_id: &str, name: &str, text: &str) -> (Content, Content, Content) {
    let call = local_call(id, call_id, name, json!({"text": text}));
    let request = request_for(&call);
    let answer = yes(&request);
    (call, request, answer)
}

fn result(call_id: &str, text: &str) -> Message {
    from_tool(vec![Content::function_result(call_id, text)])
}

/// What one run did with a conversation.
struct Settled {
    client: FakeClient,
    answer: LoopAnswer,
    session: Session,
    /// How many calls ran.
    ran: u32,
}

impl Settled {
    /// The calls and results that the model got.
    fn sent(&self) -> Vec<String> {
        exchange(&self.client)
    }

    /// The parts of the messages that the model got.
    fn check_shape(&self, expected: &[&[&str]]) {
        let requests = self.client.requests();
        let messages: Vec<Message> = requests[0].messages.visible().cloned().collect();
        assert_eq!(shape(&messages), expected);
    }
}

/// Runs this conversation. The session waits for a decision about `pending`.
async fn settle(pending: &[Content], messages: Vec<Message>) -> Settled {
    let names = ["guarded", "first_tool", "second_tool"];
    let tools = names.map(tool);
    let session = Session::new();
    record(&session, pending);
    let (client, answer) = resume(&tools, &session, messages).await;
    let ran = tools.iter().map(Tool::call_count).sum();
    Settled {
        client,
        answer,
        session,
        ran,
    }
}

#[tokio::test]
async fn test_collect_unanswered_replacement_requests_correlates_reused_call_id_by_occurrence() {
    let request = |id: &str, call: &str| {
        let call = local_call(call, "reused", "guarded", json!({"text": "new"}));
        let mut request = Content::approval_request(id, call);
        let mark = ("_replacement_approval_request".to_owned(), json!(true));
        request.additional_properties.extend([mark]);
        request
    };
    let first = request("replacement-1", "occurrence-1");
    let second = request("replacement-2", "occurrence-2");
    let messages = vec![
        assistant(vec![first.clone()]),
        assistant(vec![second.clone()]),
        user(vec![yes(&second)]),
        result("reused", "done"),
    ];
    // The second call is done. So only the first one waits.
    let end = settle(&[first], messages).await;
    assert_eq!(waiting(&end.session), ["replacement-1"]);
    assert_eq!(end.sent(), ["guarded()", "done"]);
    assert_eq!(end.ran, 0);
}

#[tokio::test]
async fn test_collect_approval_responses_consumes_matching_follow_up_request_occurrence() {
    let (_, _, first) = round("approval_1", "reused", "guarded", "first");
    let (_, request, second) = round("approval_2", "reused", "guarded", "second");
    let mut consent = Content::consent_request("https://example.com/consent");
    consent.additional_properties = [("call_id".to_owned(), json!("reused"))]
        .into_iter()
        .collect();
    let messages = vec![
        user(vec![first]),
        assistant(vec![consent]),
        user(vec![second]),
    ];
    let end = settle(&[request], messages).await;
    assert_eq!(outcome(&end.answer.response), [("reused", "second")]);
    assert!(is_settled(&end.session));
}

#[tokio::test]
async fn test_collect_approval_responses_discards_response_after_terminal_result() {
    let (first_call, first_request, stale) = round("approval_1", "reused", "guarded", "stale");
    let (call, request, answer) = round("approval_2", "reused", "guarded", "second");
    for text in ENDS {
        let messages = vec![
            assistant(vec![first_call.clone(), first_request.clone()]),
            result("reused", text),
            user(vec![stale.clone()]),
            assistant(vec![call.clone(), request.clone()]),
            user(vec![answer.clone()]),
        ];
        let end = settle(std::slice::from_ref(&request), messages).await;
        assert_eq!(outcome(&end.answer.response), [("reused", "second")]);
        assert_eq!(end.sent(), ["guarded()", text, "guarded()", "second"]);
    }
}

#[tokio::test]
async fn test_collect_unanswered_approval_requests_consumes_terminal_result() {
    let (first_call, first_request, _) = round("first", "reused", "guarded", "");
    let (call, request, _) = round("second", "reused", "guarded", "");
    for text in ENDS {
        let messages = vec![
            assistant(vec![first_call.clone(), first_request.clone()]),
            result("reused", text),
            assistant(vec![call.clone(), request.clone()]),
        ];
        let end = settle(std::slice::from_ref(&request), messages).await;
        // The call that waits is not for the model.
        assert_eq!(end.sent(), ["guarded()", text]);
        assert_eq!(waiting(&end.session), ["second"]);
        assert_eq!(end.ran, 0);
    }
}

#[tokio::test]
async fn test_collect_unanswered_approval_requests_discards_response_after_terminal_result() {
    let (first_call, first_request, stale) = round("approval_1", "reused", "guarded", "");
    let (call, request, _) = round("approval_2", "reused", "guarded", "");
    for text in ENDS {
        let messages = vec![
            assistant(vec![first_call.clone(), first_request.clone()]),
            result("reused", text),
            user(vec![stale.clone()]),
            assistant(vec![call.clone(), request.clone()]),
            result("reused", "second result"),
        ];
        let end = settle(&[], messages).await;
        let expected = ["guarded()", text, "guarded()", "second result"];
        assert_eq!(end.sent(), expected);
        assert_eq!(end.ran, 0);
    }
}

#[tokio::test]
async fn test_pending_approval_batch_filter_keeps_resolved_sibling_pair() {
    let local = Content::function_call("call_local", "local_tool", "{}");
    let hosted = hosted_call("call_hosted", "hosted_tool", json!({}), "hosted_server");
    let request = Content::approval_request("approval_hosted", hosted.clone());
    let messages = vec![
        assistant(vec![local, hosted, request.clone()]),
        result("call_local", "local result"),
        Message::user("unrelated turn"),
    ];
    let end = settle(&[request], messages).await;
    end.check_shape(&[&["function_call"], &["function_result"], &["text"]]);
    assert_eq!(end.sent(), ["local_tool()", "local result"]);
}

/// The same request again starts a new round. The old yes was for the old round.
#[tokio::test]
async fn test_collect_unanswered_approval_requests_tracks_replacement_request() {
    let (_, request, stale) = round("occurrence", "call", "guarded", "");
    let messages = vec![
        assistant(vec![request.clone()]),
        user(vec![stale]),
        assistant(vec![request.clone()]),
    ];
    let end = settle(&[request], messages).await;
    assert_eq!(waiting(&end.session), ["occurrence"]);
    assert_eq!(end.ran, 0);
    assert_eq!(sent_kinds(&end.client).len(), 0);
}

const TWO_RESULTS: [&str; 4] = [
    "first_tool()",
    "second_tool()",
    "first result",
    "second result",
];

#[tokio::test]
async fn test_replace_approval_contents_with_results_uses_result_call_ids_without_placeholders() {
    let one = round("approval_1", "call_1", "first_tool", "first result");
    let two = round("approval_2", "call_2", "second_tool", "second result");
    let pending = [one.1.clone(), two.1.clone()];
    let messages = vec![
        assistant(vec![one.0, one.1, two.0, two.1]),
        user(vec![one.2, two.2]),
    ];
    let end = settle(&pending, messages).await;
    end.check_shape(&[
        &["function_call", "function_call"],
        &["function_result", "function_result"],
    ]);
    assert_eq!(end.sent(), TWO_RESULTS);
}

/// The loop itself asked. So the session knows the order of the calls, and the order of the answers has no meaning.
#[tokio::test]
async fn test_replace_approval_contents_with_results_uses_result_call_ids_for_pending_requests() {
    let one = round("approval_1", "call_1", "first_tool", "first result");
    let two = round("approval_2", "call_2", "second_tool", "second result");
    let tools = ["first_tool", "second_tool"].map(tool);
    let session = Session::new();
    let client = FakeClient::new([agent_framework_testkit::answer(vec![one.0, two.0])]);
    let first = super::turn(&client, &tools, &session, Vec::new(), false).await;
    let mut messages = first.response().messages.clone();
    messages.push(user(vec![two.2, one.2]));
    let (client, _) = resume(&tools, &session, messages).await;
    assert_eq!(exchange(&client), TWO_RESULTS);
    let requests = client.requests();
    let messages: Vec<Message> = requests[0].messages.visible().cloned().collect();
    let expected = [["function_call"; 2], ["function_result"; 2]];
    assert_eq!(shape(&messages), expected);
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_allows_reused_call_id_after_completion() {
    let (_, request, answer) = round("approval_2", "reused", "guarded", "second output");
    let messages = vec![
        assistant(vec![Content::function_call("reused", "guarded", "{}")]),
        result("reused", "first output"),
        assistant(vec![request.clone()]),
        user(vec![answer]),
    ];
    let end = settle(&[request], messages).await;
    let expected = ["guarded()", "first output", "guarded()", "second output"];
    assert_eq!(end.sent(), expected);
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_deduplicates_replayed_approval_request() {
    let (call, request, answer) = round("approval_1", "call_1", "guarded", "done");
    let messages = vec![
        assistant(vec![call]),
        assistant(vec![request.clone()]),
        assistant(vec![request.clone()]),
        user(vec![answer]),
    ];
    let end = settle(&[request], messages).await;
    assert_eq!(end.sent(), ["guarded()", "done"]);
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_ignores_already_resolved_response() {
    let (old_call, old_request, old) = round("approval_old", "reused", "guarded", "stale");
    let (call, request, answer) = round("approval_new", "reused", "guarded", "new result");
    for text in ENDS {
        let messages = vec![
            assistant(vec![old_call.clone(), old_request.clone()]),
            user(vec![old.clone()]),
            result("reused", text),
            assistant(vec![call.clone(), request.clone()]),
            user(vec![answer.clone()]),
        ];
        let end = settle(std::slice::from_ref(&request), messages).await;
        assert_eq!(end.sent(), ["guarded()", text, "guarded()", "new result"]);
        assert_eq!((sent_kinds(&end.client).len(), end.ran), (4, 1));
    }
}

/// An old call, and two new ones that wait. The caller answers both in one input.
async fn three_rounds(last: fn(&Content) -> Content, third: &str) {
    let (call_2, request_2, answer_2) = round("approval_2", "reused", "guarded", "second output");
    let (call_3, request_3, _) = round("approval_3", "reused", "guarded", "third output");
    let messages = vec![
        assistant(vec![Content::function_call("reused", "guarded", "{}")]),
        result("reused", "first output"),
        assistant(vec![call_2]),
        assistant(vec![request_2.clone()]),
        user(vec![answer_2]),
        assistant(vec![call_3]),
        assistant(vec![request_3.clone()]),
        user(vec![last(&request_3)]),
    ];
    let end = settle(&[request_2, request_3], messages).await;
    let expected = [
        "guarded()",
        "first output",
        "guarded()",
        "second output",
        "guarded()",
        third,
    ];
    assert_eq!(end.sent(), expected);
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_correlates_reused_call_id_occurrences() {
    three_rounds(no, REFUSED).await;
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_correlates_reused_call_id_pending_requests() {
    three_rounds(yes, "third output").await;
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_keeps_multi_content_group_with_reused_call_id()
{
    let arguments = json!({"link": "https://example.com/consent"});
    let first_call = local_call("approval_1", "reused", "guarded", arguments);
    let first = request_for(&first_call);
    let (call, request, answer) = round("approval_2", "reused", "guarded", "second output");
    let messages = vec![
        assistant(vec![first_call, first.clone()]),
        user(vec![yes(&first)]),
        assistant(vec![call, request.clone()]),
        user(vec![answer]),
    ];
    let end = settle(&[first, request], messages).await;
    let messages = &end.answer.response.messages;
    let contents = messages.iter().flat_map(|message| &message.contents);
    let links = contents.filter_map(|content| match &content.kind {
        ContentKind::ConsentRequest(consent) => Some(consent.consent_link.as_str()),
        _ => None,
    });
    let expected = [
        "https://example.com/consent-1",
        "https://example.com/consent-2",
    ];
    assert_eq!(links.collect::<Vec<_>>(), expected);
    // The first call also has an end, so no service gets a call without a result.
    let results = outcome(&end.answer.response);
    assert!(results[0].1.starts_with("Error: OAuth consent is required"));
    assert_eq!(results[1..], [("reused", "second output")]);
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_resolves_rejected_request() {
    let (call, request, _) = round("approval", "call_rejected", "guarded", "");
    let messages = vec![
        assistant(vec![call, request.clone()]),
        user(vec![no(&request)]),
    ];
    let end = settle(&[request], messages).await;
    assert_eq!(end.sent(), ["guarded()", REFUSED]);
    assert_eq!(outcome(&end.answer.response), [("call_rejected", REFUSED)]);
    assert_eq!(end.ran, 0);
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_skips_results_without_call_id() {
    let (call, request, answer) = round("approval_1", "call_1", "first_tool", "first result");
    let ignored = Content::function_result("", "ignored result");
    let messages = vec![
        assistant(vec![call, request.clone()]),
        user(vec![ignored, answer]),
    ];
    let end = settle(&[request], messages).await;
    assert_eq!(outcome(&end.answer.response), [("call_1", "first result")]);
    let sent = end.sent();
    let own = sent.iter().position(|line| line == "first result");
    assert_eq!((sent[0].as_str(), own), ("first_tool()", Some(1)));
}

#[tokio::test]
async fn test_replace_approval_contents_with_results_prunes_emptied_messages() {
    let one = round("approval_1", "call_1", "first_tool", "first result");
    let two = round("approval_2", "call_2", "second_tool", "second result");
    let pending = [one.1.clone(), two.1.clone()];
    let messages = vec![
        assistant(vec![one.0, two.0]),
        assistant(vec![one.1, two.1]),
        user(vec![one.2, two.2]),
    ];
    let end = settle(&pending, messages).await;
    end.check_shape(&[
        &["function_call", "function_call"],
        &["function_result", "function_result"],
    ]);
    assert_eq!(end.answer.response.text(), DONE);
}
