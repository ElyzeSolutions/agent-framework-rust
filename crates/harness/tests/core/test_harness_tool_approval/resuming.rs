//! A run goes on after the answer of a person.

use agent_framework_agent::FileHistory;
use agent_framework_core::types::{Content, ContentKind};
use agent_framework_core::{History, Session, Tool, ToolError};
use agent_framework_testkit::{Logs, answer, update};
use serde_json::json;

use crate::talk::{Talk, count, empty_call, free, guarded, message_kinds, user, yes};

const REFUSED: &str = "Error: Tool call invocation was rejected by user.";

/// How the caller answers.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is a case of the test"
)]
struct Case {
    is_approved: bool,
    is_streamed: bool,
    /// The request has the `call_id` as its id, as in old sessions.
    is_old: bool,
    /// A second answer to the same request says the contrary for another call.
    has_double: bool,
}

#[tokio::test]
async fn test_approval_resume_returns_result_without_mutating_inputs() {
    for number in 0..16 {
        let bit = |place: u32| number >> place & 1 == 1;
        resume(Case {
            is_approved: bit(0),
            is_streamed: bit(1),
            is_old: bit(2),
            has_double: bit(3),
        })
        .await;
    }
}

async fn resume(case: Case) {
    let logs = Logs::start();
    let tool = guarded("guarded_tool", "approved result");
    let mut talk = Talk::plain(tool.clone()).streamed(case.is_streamed);
    talk.calls([empty_call("call_guarded", "guarded_tool")]);
    let first = talk.run("run guarded").await;
    let mut request = first.requests()[0].clone();
    if case.is_old {
        let ContentKind::ApprovalRequest(body) = &mut request.kind else {
            panic!("not a request");
        };
        body.id = "call_guarded".to_owned();
        let mut state = talk.session.state().unwrap();
        let record = &mut state["tool_approval"];
        record["pending_approval_requests"][0]["id"] = json!("call_guarded");
        record["already_approved_approval_request_groups"][0]["approval_request_ids"] =
            json!(["call_guarded"]);
        talk.session = Session::new();
        for (key, value) in state {
            talk.session.set(&key, value);
        }
    }
    let decision = request.to_approval_response(case.is_approved).unwrap();
    let mut contents = vec![decision.clone()];
    if case.has_double {
        let mut other = (*request.as_approval_request().unwrap().function_call).clone();
        other.as_function_call_mut().unwrap().id = Some("af-call-conflicting-duplicate".into());
        let id = &decision.as_approval_response().unwrap().id;
        contents.push(Content::approval_response(
            id,
            !case.is_approved,
            Some(other),
        ));
    }
    let before = logs.warnings().len();
    talk.says("done");
    let second = talk.run(user(contents)).await;
    if case.is_streamed {
        assert_eq!(second.kinds(), [["function_result"], ["text"]]);
    }
    assert_eq!(message_kinds(&second), [["function_result"], ["text"]]);
    let result = second.response().messages[0].contents[0].as_function_result();
    let result = result.unwrap();
    assert_eq!(result.call_id, "call_guarded");
    let text = if case.is_approved {
        "approved result"
    } else {
        REFUSED
    };
    assert_eq!(result.text(), text);
    let ran = u32::from(case.is_approved);
    assert_eq!(tool.call_count(), ran);
    let warnings = logs.warnings().split_off(before);
    let (old, other): (Vec<_>, Vec<_>) = warnings
        .into_iter()
        .partition(|warning| warning.contains("the id of an old request"));
    assert_eq!(old.is_empty(), !case.is_old, "{old:?}");
    assert_eq!(other.len(), usize::from(case.has_double), "{other:?}");
    assert_eq!(
        message_kinds(&first),
        [["function_call", "function_approval_request"]]
    );
    // The same answer again does nothing.
    let before = logs.warnings().len();
    talk.goes(yes(&request)).await;
    assert_eq!(tool.call_count(), ran);
    assert!(logs.warnings().len() > before);
}

#[tokio::test]
async fn test_approval_resume_replays_reasoning_with_function_call_group() {
    for is_streamed in [false, true] {
        let talk = Talk::plain([guarded("reasoning_tool", "approved result")]);
        let talk = talk.streamed(is_streamed);
        let mut reasoning = Content::reasoning("I need to run the tool");
        let ContentKind::Reasoning(body) = &mut reasoning.kind else {
            panic!("not a reasoning");
        };
        body.id = Some("reasoning_1".to_owned());
        body.protected_data = Some("encrypted-reasoning".to_owned());
        let reasoning = reasoning.with_property("status", "completed");
        let call = empty_call("call_reasoning", "reasoning_tool");
        if is_streamed {
            talk.then(vec![update(vec![reasoning]), update(vec![call])]);
        } else {
            talk.then(answer(vec![reasoning, call]));
        }
        let first = talk.run("run with reasoning").await;
        talk.says("done");
        let resumed = talk.run(yes(&first.requests()[0])).await;
        let request = talk.last_request();
        let contents: Vec<_> = request.iter().flat_map(|one| &one.contents).collect();
        let kinds: Vec<_> = contents.iter().map(|one| one.type_name()).collect();
        assert_eq!(
            kinds,
            ["text", "text_reasoning", "function_call", "function_result"]
        );
        let ContentKind::Reasoning(replayed) = &contents[1].kind else {
            panic!("not a reasoning");
        };
        assert_eq!(replayed.id.as_deref(), Some("reasoning_1"));
        assert_eq!(
            replayed.protected_data.as_deref(),
            Some("encrypted-reasoning")
        );
        assert!(message_kinds(&first)[0].contains(&"text_reasoning"));
        assert_eq!(message_kinds(&resumed), [["function_result"], ["text"]]);
    }
}

#[tokio::test]
async fn test_approval_resume_filters_resolved_control_items_from_file_history() {
    let folder = tempfile::tempdir().unwrap();
    let tool = guarded("guarded_history_tool", "approved result");
    let history = History::new(FileHistory::new(folder.path()).unwrap());
    let talk = Talk::build(|agent| agent.tools(tool.clone()).provider(history));
    talk.calls([empty_call("call_guarded_history", "guarded_history_tool")]);
    let first = talk.run("run guarded").await;
    talk.says("done");
    talk.goes(yes(&first.requests()[0])).await;
    talk.says("later");
    talk.goes("unrelated later turn").await;
    let request = talk.last_request();
    assert_eq!(count(&request, "function_call"), 1);
    assert_eq!(count(&request, "function_result"), 1);
    assert_eq!(count(&request, "function_approval_request"), 0);
    assert_eq!(count(&request, "function_approval_response"), 0);
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn test_pending_approval_from_file_history_stays_resumable_without_model_orphan() {
    let folder = tempfile::tempdir().unwrap();
    let tool = guarded("guarded_pending_tool", "approved result");
    let history = History::new(FileHistory::new(folder.path()).unwrap());
    let talk = Talk::build(|agent| agent.tools(tool.clone()).provider(history));
    talk.calls([empty_call("call_pending_history", "guarded_pending_tool")]);
    let first = talk.run("run guarded").await;
    talk.says("unrelated answer");
    let unrelated = talk.run("unrelated turn").await;
    assert_eq!(unrelated.response().text(), "unrelated answer");
    let request = talk.last_request();
    assert_eq!(count(&request, "function_call"), 0);
    assert_eq!(count(&request, "function_approval_request"), 0);
    assert_eq!(tool.call_count(), 0);
    talk.says("done");
    let resumed = talk.run(yes(&first.requests()[0])).await;
    assert_eq!(resumed.response().text(), "done");
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn test_approval_resume_returns_all_user_input_requests_without_another_model_call() {
    const LINKS: [&str; 3] = [
        "https://example.com/consent-1",
        "https://example.com/consent-2",
        "https://example.com/consent-3",
    ];
    for is_streamed in [false, true] {
        let schema = json!({"type": "object", "properties": {}});
        let oauth = Tool::with_schema(
            "oauth_tool",
            "",
            schema,
            |_: agent_framework_core::types::JsonMap, _| {
                let contents: Vec<_> = LINKS.map(Content::consent_request).into();
                std::future::ready(Err::<String, _>(ToolError::NeedsInput(contents)))
            },
        );
        let oauth = oauth.needs_approval();
        let talk = Talk::plain(oauth.clone()).streamed(is_streamed);
        talk.calls([empty_call("call_oauth", "oauth_tool")])
            .says("unexpected model call");
        let first = talk.run("run oauth").await;
        let resumed = talk.run(yes(&first.requests()[0])).await;
        assert_eq!(talk.client.calls(), 1);
        let links = |contents: Vec<Content>| -> Vec<String> {
            let links = contents.iter().filter_map(|content| match &content.kind {
                ContentKind::ConsentRequest(consent) => Some(consent.consent_link.clone()),
                _ => None,
            });
            links.collect()
        };
        assert_eq!(links(resumed.requests()), LINKS);
        if is_streamed {
            let contents = resumed.updates.iter().flat_map(|update| &update.contents);
            assert_eq!(links(contents.cloned().collect()), LINKS);
        }
        let consent = "oauth_consent_request";
        assert_eq!(
            message_kinds(&resumed),
            [vec!["function_result"], vec![consent; 3]]
        );
        let roles = resumed.response().messages.iter();
        let roles: Vec<_> = roles.map(|message| message.role.as_str()).collect();
        assert_eq!(roles, ["tool", "assistant"]);
        assert_eq!(oauth.call_count(), 1);
    }
}

#[tokio::test]
async fn test_approval_resume_allows_same_name_tool_upgrade() {
    let old = guarded("guarded_tool", "old");
    let new = guarded("guarded_tool", "new");
    let talk = Talk::plain(old.clone());
    talk.calls([empty_call("guarded_call", "guarded_tool")]);
    let first = talk.run("run guarded").await;
    let mut upgraded = Talk::plain(new.clone());
    upgraded.session = talk.session.clone();
    upgraded.says("done");
    upgraded.goes(yes(&first.requests()[0])).await;
    assert_eq!((old.call_count(), new.call_count()), (0, 1));
}

#[tokio::test]
async fn test_approval_resume_does_not_execute_when_recorded_tool_disappears() {
    let tool = guarded("guarded_tool", "guarded");
    let other = free("other_tool", "other");
    let talk = Talk::plain(tool.clone());
    talk.calls([empty_call("guarded_call", "guarded_tool")]);
    let first = talk.run("run guarded").await;
    let mut changed = Talk::plain(other.clone());
    changed.session = talk.session.clone();
    changed.says("done");
    changed.goes(yes(&first.requests()[0])).await;
    assert_eq!((tool.call_count(), other.call_count()), (0, 0));
}
