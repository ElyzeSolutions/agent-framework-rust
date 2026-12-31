//! The caller sees one request after the other.

use agent_framework_core::Tool;
use agent_framework_core::types::AgentResponseUpdate;
use agent_framework_harness::ToolApproval;
use agent_framework_testkit::update;

use crate::talk::{Talk, approvals, empty_call, free, guarded, names, streamed_approvals, yes};

#[tokio::test]
async fn test_tool_approval_middleware_queues_multiple_approval_requests() {
    let (first, second) = (
        guarded("first_tool", "first"),
        guarded("second_tool", "second"),
    );
    let talk = Talk::new([first.clone(), second.clone()], ToolApproval::new());
    talk.calls([
        empty_call("call_first", "first_tool"),
        empty_call("call_second", "second_tool"),
    ]);
    let one = talk.run("call both").await;
    assert_eq!(names(&approvals(&one)), ["first_tool"]);
    let two = talk.run(yes(&approvals(&one)[0])).await;
    assert_eq!(names(&approvals(&two)), ["second_tool"]);
    assert_eq!((first.call_count(), second.call_count()), (0, 0));
    assert_eq!(talk.client.calls(), 1);
    talk.says("done");
    let last = talk.run(yes(&approvals(&two)[0])).await;
    assert_eq!(last.response().text(), "done");
    assert_eq!((first.call_count(), second.call_count()), (1, 1));
}

#[tokio::test]
async fn test_tool_approval_middleware_queues_streamed_approval_requests() {
    let tools = [
        guarded("first_streamed_tool", "first"),
        guarded("second_streamed_tool", "second"),
    ];
    let talk = Talk::new(tools.clone(), ToolApproval::new()).streamed(true);
    talk.then(vec![
        update(vec![empty_call("call_first", "first_streamed_tool")]),
        update(vec![empty_call("call_second", "second_streamed_tool")]),
    ]);
    let one = talk.run("call both").await;
    let requests = streamed_approvals(&one);
    assert_eq!(names(&requests), ["first_streamed_tool"]);
    let two = talk.run(yes(&requests[0])).await;
    let requests = streamed_approvals(&two);
    assert_eq!(names(&requests), ["second_streamed_tool"]);
    let calls = || tools.each_ref().map(Tool::call_count);
    assert_eq!(calls(), [0, 0]);
    talk.says("done");
    let last = talk.run(yes(&requests[0])).await;
    let text: String = last.updates.iter().map(AgentResponseUpdate::text).collect();
    assert_eq!(text, "done");
    assert_eq!(last.response().text(), "done");
    assert_eq!(calls(), [1, 1]);
}

#[tokio::test]
async fn test_tool_approval_middleware_preserves_hidden_mixed_batch_requests() {
    let lookup = free("lookup_records", "records");
    let write = guarded("write_record", "written");
    let talk = Talk::new([lookup.clone(), write.clone()], ToolApproval::new());
    talk.calls([
        empty_call("call_lookup", "lookup_records"),
        empty_call("call_write", "write_record"),
    ]);
    let first = talk.run("lookup and write").await;
    talk.says("done");
    let second = talk.run(yes(&approvals(&first)[0])).await;
    assert_eq!(second.response().text(), "done");
    assert_eq!((lookup.call_count(), write.call_count()), (1, 1));
}
