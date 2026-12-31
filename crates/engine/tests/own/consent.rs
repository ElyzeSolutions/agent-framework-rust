//! A tool needs a consent of a person. These are the halves of Python tests that need no approval first. The other halves are with the
//! approvals.

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Session, Tool, ToolError, ToolMode};
use agent_framework_testkit::{FakeClient, Play, answer, contents, kinds, options, results, say};
use serde_json::json;

use super::{call, gives, with_conversation};

const LINK: &str = "https://consent.example.com/authorize";

fn needs(parts: Vec<Content>) -> Tool {
    let schema = json!({"type": "object"});
    Tool::with_schema("consent", "", schema, move |_: JsonMap, _| {
        std::future::ready(Err::<String, _>(ToolError::NeedsInput(parts.clone())))
    })
}

fn two_calls() -> Vec<Content> {
    vec![call("c1", "completed"), call("c2", "consent")]
}

/// See `test_oauth_consent_reconciles_real_results_and_advances_service_history` in Python.
#[tokio::test]
async fn the_service_gets_the_results_before_the_caller_sees_the_consent() {
    for is_streamed in [false, true] {
        let mut settled = with_conversation(say("hidden settlement reply"), "resp_settled");
        settled.response_id = Some("resp_settled".to_owned());
        let client = FakeClient::new([
            with_conversation(answer(two_calls()), "resp_calls"),
            settled,
        ]);
        let consent = needs(vec![Content::consent_request(LINK)]);
        let session = Session::new();
        let play = Play::new(&client, options(&[gives("completed", "kept"), consent]));
        let played = play.session(&session).run(is_streamed).await;
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let options = &requests[1].options;
        assert_eq!(options.conversation_id.as_deref(), Some("resp_calls"));
        assert_eq!(options.tool_choice.as_ref().unwrap().mode, ToolMode::None);
        let sent: Vec<_> = requests[1].messages.visible().cloned().collect();
        assert_eq!(kinds(&sent), ["function_result", "function_result"]);
        assert_eq!(results(&sent)[0], ("c1", "kept"));
        let response = played.response();
        assert!(kinds(&response.messages).contains(&"oauth_consent_request"));
        assert!(!response.text().contains("hidden"));
        assert_eq!(response.response_id.as_deref(), Some("resp_settled"));
        assert_eq!(response.conversation_id.as_deref(), Some("resp_settled"));
        assert_eq!(session.service_id(), Some(json!("resp_settled")));
        assert_eq!(
            played.kinds().contains(&"oauth_consent_request"),
            is_streamed
        );
    }
}

/// See `test_oauth_consent_with_multiple_terminal_results_is_a_tool_failure` in Python.
#[tokio::test]
async fn a_consent_with_two_results_is_a_failure_of_the_tool() {
    for is_streamed in [false, true] {
        let parts = vec![
            Content::function_result("unbound", "first"),
            Content::function_result("unbound", "second"),
            Content::consent_request(LINK),
        ];
        let client = FakeClient::new([
            with_conversation(answer(two_calls()), "service-calls"),
            with_conversation(say("done"), "service-done"),
        ]);
        let play = Play::new(
            &client,
            options(&[gives("completed", "kept"), needs(parts)]),
        );
        let played = play.session(&Session::new()).run(is_streamed).await;
        let response = played.response();
        assert_eq!(response.messages.last().unwrap().text(), "done");
        assert_eq!(client.calls(), 2);
        let expected = [("c1", "kept"), ("c2", "Error: Function failed.")];
        assert_eq!(results(&response.messages), expected);
        let all = contents(&response.messages);
        let exceptions: Vec<_> = all
            .iter()
            .filter_map(|content| content.as_function_result()?.exception.as_deref())
            .collect();
        let text =
            "An OAuth consent interruption must contain at most one terminal function result.";
        assert_eq!(exceptions, [text]);
        assert!(!kinds(&response.messages).contains(&"oauth_consent_request"));
        assert!(!played.kinds().contains(&"oauth_consent_request"));
    }
}
