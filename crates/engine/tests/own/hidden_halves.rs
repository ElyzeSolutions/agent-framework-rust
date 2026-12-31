//! Compaction can hide a call that waits for a person. When its result comes later, the model gets both.

use agent_framework_core::transcript::{GroupKind, GroupMark, Marks};
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_testkit::{FakeClient, Play, describe, options, say};

use super::call;

/// A message that compaction hid as a part of this group.
fn hidden(mut message: Message, group: &str) -> Message {
    let mut marks = Marks {
        group: Some(GroupMark::new(group, GroupKind::ToolCall, 1, false)),
        ..Marks::default()
    };
    marks.exclude("test");
    marks.write(&mut message.additional_properties);
    message
}

fn assistant(content: Content) -> Message {
    Message::new(Role::ASSISTANT, vec![content])
}

#[tokio::test]
async fn a_late_result_shows_its_hidden_call_again() {
    let old = Message::tool(vec![Content::function_result("0", "old")]);
    let late = |id: &str| Message::tool(vec![Content::function_result(id, "ok")]);
    let calls = Message::new(Role::ASSISTANT, vec![call("1", "work"), call("2", "work")]);
    let messages = vec![
        hidden(assistant(call("0", "work")), "a"),
        hidden(old, "a"),
        hidden(assistant(Content::reasoning("why")), "b"),
        hidden(calls, "b"),
        // One of the results was there already, and it is hidden too.
        hidden(late("1"), "b"),
        hidden(Message::user("next"), "c"),
        late("2"),
        Message::user("more"),
    ];
    let client = FakeClient::new([say("done")]);
    let play = Play::new(&client, options(&[]));
    play.messages(messages).whole().await.unwrap();
    let request = &client.requests()[0];
    let expected = [
        "assistant:text_reasoning",
        "assistant:function_call:1",
        "assistant:function_call:2",
        "tool:function_result:1",
        "tool:function_result:2",
        "user:text:more",
    ];
    assert_eq!(describe(request.messages.visible()), expected);
}
