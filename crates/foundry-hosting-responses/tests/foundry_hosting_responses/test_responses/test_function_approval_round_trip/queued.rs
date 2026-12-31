//! The caller gets the questions of a batch one after the other.

use agent_framework_core::keys;
use agent_framework_foundry_hosting_responses::HistorySource;
use serde_json::{Value, json};

use crate::support::approvals::{Guarded, decide, pending};
use crate::support::models::kept;
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reply};

/// The path in the only question of an answer.
fn path(reply: &Reply) -> Value {
    let items = reply.output_of("mcp_approval_request");
    assert_eq!(items.len(), 1);
    let arguments: Value = serde_json::from_str(items[0]["arguments"].as_str().unwrap()).unwrap();
    arguments["path"].clone()
}

/// How many questions the session has, how many of them the caller did not see yet, and how many answers wait.
fn counts(sessions: &Sessions, reply: &Reply) -> [usize; 3] {
    let session = sessions.get(&reply.id()).unwrap();
    let state: Value = session.get(keys::APPROVALS).unwrap().unwrap();
    let count = |name: &str| state[name].as_array().map_or(0, Vec::len);
    let [queued, collected] =
        ["queued_approval_requests", "collected_approval_responses"].map(count);
    [pending(&session).len(), queued, collected]
}

#[tokio::test]
async fn test_middleware_queued_approvals_are_issued_one_at_a_time() {
    for is_stream in [false, true] {
        let guarded = Guarded::queued(&["/safe", "/other"]);
        let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
        let caller = Caller::local(host);
        let first = caller.say("Hello", is_stream).await;
        assert_eq!(path(&first), "/safe");
        assert_eq!(counts(&sessions, &first), [2, 1, 0]);
        let no = vec![decide(&first.question(), false)];
        let second = caller.reply_to(&first, no, is_stream).await;
        assert_eq!(path(&second), "/other");
        assert_eq!(counts(&sessions, &second), [2, 0, 1]);
        guarded.assert_ran(&[], 1);
        let yes = vec![decide(&second.question(), true)];
        caller.reply_to(&second, yes, is_stream).await.complete();
        guarded.assert_ran(&["/other"], 2);
        let heard = json!(guarded.last()).to_string();
        assert!(heard.contains("rejected"));
        assert_eq!(heard.matches("Hello").count(), 1);
    }
}
