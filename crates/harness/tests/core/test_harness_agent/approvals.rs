//! Approvals, late messages, and the middleware of the program.

use agent_framework_core::MiddlewareSet;
use agent_framework_engine::enqueue_messages;
use agent_framework_harness::ToolApproval;
use agent_framework_harness::approval::always_approve_tool;

use crate::harness::{Count, talk};
use crate::talk::{Talk, approvals, empty_call, guarded, user};

/// True when a yes for the tool counts for the next call too.
async fn remembers(talk: &Talk) -> bool {
    talk.calls([empty_call("1", "write")]);
    let asked = approvals(&talk.run("Go").await);
    talk.calls([empty_call("2", "write")]);
    let always = always_approve_tool(&asked[0], None).unwrap();
    let played = talk.says("done").run(user(vec![always])).await;
    approvals(&played).is_empty()
}

#[tokio::test]
async fn test_create_harness_agent_adds_tool_approval_by_default() {
    let talk = talk(|harness| harness.agent(|agent| agent.tools(guarded("write", "ok"))));
    assert!(remembers(&talk).await);
}

#[tokio::test]
async fn test_create_harness_agent_disable_tool_auto_approval() {
    let talk = talk(|harness| {
        let harness = harness.without_standing_approvals();
        harness.agent(|agent| agent.tools(guarded("write", "ok")))
    });
    assert!(!remembers(&talk).await);
}

#[tokio::test]
async fn test_create_harness_agent_passes_auto_approval_rules() {
    let write = guarded("write", "ok");
    let tool = write.clone();
    let talk = talk(|harness| {
        let approvals = ToolApproval::new().approve_if(|call| call.name == "write");
        let harness = harness.approvals(approvals);
        harness.agent(|agent| agent.tools(tool))
    });
    talk.calls([empty_call("1", "write")]);
    let played = talk.says("done").run("Go").await;
    assert_eq!(played.response().text(), "done");
    assert_eq!(write.call_count(), 1);
}

#[tokio::test]
async fn test_create_harness_agent_adds_message_injection_by_default() {
    let talk = talk(|harness| harness);
    enqueue_messages(&talk.session, "One more thing").unwrap();
    talk.says("ok").goes("Go").await;
    let request = talk.last_request();
    assert!(
        request
            .iter()
            .any(|message| message.text() == "One more thing")
    );
}

/// The approvals run the agent again after a call that a rule allows. Middleware inside of them sees both runs.
#[tokio::test]
async fn test_create_harness_agent_tool_approval_outermost_with_user_middleware() {
    let seen = Count::default();
    let own = MiddlewareSet::new().with_agent(seen.clone());
    let talk =
        talk(|harness| harness.agent(|agent| agent.tools(guarded("write", "ok")).middleware(own)));
    assert!(remembers(&talk).await);
    assert_eq!(seen.get(), 3);
}

#[tokio::test]
async fn test_create_harness_agent_disable_tool_auto_approval_preserves_user_middleware() {
    let seen = Count::default();
    let own = MiddlewareSet::new().with_agent(seen.clone());
    let talk = talk(|harness| {
        let harness = harness.without_standing_approvals();
        harness.agent(|agent| agent.middleware(own))
    });
    enqueue_messages(&talk.session, "One more thing").unwrap();
    talk.says("ok").goes("Go").await;
    assert_eq!(seen.get(), 1);
    assert_eq!(talk.last_request().len(), 2);
}

/// Without the approvals a run needs no session. The middleware for them is not there.
#[tokio::test]
async fn test_create_harness_agent_no_middleware_when_tool_approval_disabled_and_none() {
    let talk = talk(|harness| {
        let harness = harness.without_standing_approvals();
        harness.agent(|agent| agent.tools(guarded("write", "ok")))
    });
    talk.calls([empty_call("1", "write")]);
    let asked = approvals(&talk.run_with("Go", |request| request.session = None).await);
    assert_eq!(asked.len(), 1);
    assert!(!talk.session.contains("tool_approval"));
}
