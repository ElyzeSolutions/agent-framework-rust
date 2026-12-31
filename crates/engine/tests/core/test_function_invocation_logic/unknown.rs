//! The model calls a tool that nobody has.

use agent_framework_core::types::{Content, Error, JsonMap};
use agent_framework_core::{ChatContext, MiddlewareSet, Session, Tool, ToolMode, from_fn};
use agent_framework_engine::{HistoryOwner, LOCAL_HISTORY_CONVERSATION};
use agent_framework_testkit::{
    FakeClient, Play, Played, answer, options, partial, results, say, tool, update,
};
use serde_json::json;

use super::{call, empty_call, processed};

const NOT_FOUND: &str = "Error: Requested function \"unknown_function\" not found";

async fn call_unknown(is_streamed: bool, stops: bool) -> (Played, usize) {
    let known = tool("known_function", &["arg1"], processed);
    let call = call("1", "unknown_function", "value1");
    let client = if is_streamed {
        FakeClient::new([
            vec![update(vec![call])],
            vec![update(vec![Content::text("done")])],
        ])
    } else {
        FakeClient::new([answer(vec![call]), say("done")])
    };
    let play = Play::new(&client, options(std::slice::from_ref(&known)));
    let play = play.config(|config| config.stops_on_unknown_tool = stops);
    let played = play.run(is_streamed).await;
    assert_eq!(known.call_count(), 0);
    (played, client.calls())
}

fn assert_not_found(error: &Error) {
    assert!(error.message().contains(NOT_FOUND), "{error}");
}

#[tokio::test]
async fn test_function_invocation_config_terminate_on_unknown_calls_false() {
    let (played, calls) = call_unknown(false, false).await;
    let messages = &played.response().messages;
    assert_eq!((messages.len(), calls), (3, 2));
    let results = results(&messages[1..2]);
    assert!(results[0].1.starts_with(NOT_FOUND), "{results:?}");
}

#[tokio::test]
async fn test_function_invocation_config_terminate_on_unknown_calls_true() {
    let (played, calls) = call_unknown(false, true).await;
    assert_not_found(&played.end.unwrap_err());
    assert_eq!(calls, 1);
}

#[tokio::test]
async fn test_streaming_function_invocation_config_terminate_on_unknown_calls_false() {
    let (played, calls) = call_unknown(true, false).await;
    let result = played
        .contents()
        .find_map(Content::as_function_result)
        .unwrap();
    assert!(result.text().starts_with(NOT_FOUND));
    assert_eq!(calls, 2);
}

#[tokio::test]
async fn test_streaming_function_invocation_config_terminate_on_unknown_calls_true() {
    let (played, calls) = call_unknown(true, true).await;
    assert_not_found(&played.end.unwrap_err());
    assert_eq!(calls, 1);
}

#[tokio::test]
async fn test_mixed_batch_fatal_unknown_precedes_every_pause() {
    for is_unknown_first in [true, false] {
        let guarded = tool("approval_func", &[], |_| "approved".to_owned()).needs_approval();
        let safe = tool("safe_func", &[], |_| "safe".to_owned());
        let host = Tool::declaration("host_func", "Handled by the caller", json!({}));
        let mut calls = vec![
            empty_call("host", "host_func"),
            empty_call("approval", "approval_func"),
            empty_call("safe", "safe_func"),
        ];
        let place = if is_unknown_first { 0 } else { calls.len() };
        calls.insert(place, empty_call("unknown", "unknown_function"));
        let client = FakeClient::new([answer(calls)]);
        let play = Play::new(&client, options(&[host, guarded.clone(), safe.clone()]));
        let play = play.config(|config| config.stops_on_unknown_tool = true);
        let error = play.whole().await.unwrap_err();
        assert_not_found(&error);
        assert_eq!((guarded.call_count(), safe.call_count()), (0, 0));
        // The caller gets each call with a result, so the history stays complete.
        assert_eq!(results(&partial(&error).messages).len(), 4);
    }
}

#[tokio::test]
async fn test_fatal_unknown_settles_service_conversation() {
    for is_streamed in [false, true] {
        let known = tool("known_function", &[], |_| "known".to_owned());
        let calls = vec![
            empty_call("unknown", "unknown_function"),
            empty_call("known", "known_function"),
        ];
        let mut first = answer(calls);
        first.conversation_id = Some("resp_1".to_owned());
        let mut settled = say("settled");
        settled.conversation_id = Some("resp_2".to_owned());
        let client = FakeClient::new([first, settled]);
        let session = Session::new();
        let play = Play::new(&client, options(std::slice::from_ref(&known))).session(&session);
        let play = play.config(|config| config.stops_on_unknown_tool = true);
        assert_not_found(&play.run(is_streamed).await.end.unwrap_err());
        assert_eq!(known.call_count(), 0);
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let settlement = &requests[1];
        assert_eq!(
            settlement.options.conversation_id.as_deref(),
            Some("resp_1")
        );
        let choice = settlement.options.tool_choice.as_ref().unwrap();
        assert_eq!(choice.mode(), ToolMode::None);
        let contents = settlement
            .messages
            .visible()
            .flat_map(|message| &message.contents);
        let sent: Vec<_> = contents
            .filter_map(Content::as_function_result)
            .map(|result| {
                assert!(result.text().contains("unknown_function"));
                (result.call_id.as_str(), result.exception.as_deref())
            })
            .collect();
        assert_eq!(
            sent,
            [("unknown", Some("KeyError")), ("known", Some("KeyError"))]
        );
        assert_eq!(session.service_id(), Some(json!("resp_2")));
    }
}

#[tokio::test]
async fn test_fatal_unknown_with_local_history_makes_no_settlement_request() {
    for is_streamed in [false, true] {
        // A history that saves after each model call marks its answers.
        let history = MiddlewareSet::new().with_chat(from_fn(|context: &mut ChatContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                context.change_reply(|reply| {
                    reply.map_response(|mut response| {
                        response.conversation_id = Some(LOCAL_HISTORY_CONVERSATION.to_owned());
                        Ok(response)
                    })
                });
                Ok(())
            })
        }));
        let known = tool("known_function", &[], |_: &JsonMap| "known".to_owned());
        let client = FakeClient::new([answer(vec![empty_call("unknown", "unknown_function")])]);
        let session = Session::new();
        let play = Play::new(&client, options(&[known]))
            .session(&session)
            .middleware(history);
        let play = play.config(|config| config.stops_on_unknown_tool = true);
        let play = play.request(|request| request.history = HistoryOwner::Program);
        assert_not_found(&play.run(is_streamed).await.end.unwrap_err());
        assert_eq!(client.calls(), 1);
        assert_eq!(session.service_id(), None);
    }
}
