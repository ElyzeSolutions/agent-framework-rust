//! The kept frames of a turn. A second request with the same call id shows them.

use agent_framework_core::types::{
    AgentResponseUpdate, Annotation, Content, FinishReason, MergeMode, Role, UsageDetails,
};
use agent_framework_workflows::{Context, DataValue, Executor, WorkflowBuilder};
use serde_json::{Value, json};

use super::{call, giving, text};
use crate::support::flows::{host, text_turn};
use crate::support::states::States;
use crate::support::{Caller, Reply};

const LIMIT: usize = 4096;

pub(super) fn update(text: &str) -> AgentResponseUpdate {
    AgentResponseUpdate {
        role: Some(Role::ASSISTANT),
        message_id: Some("message-1".to_owned()),
        response_id: Some("response-1".to_owned()),
        ..AgentResponseUpdate::new(vec![Content::text(text)])
    }
}

fn updates(texts: impl IntoIterator<Item = &'static str>) -> Vec<DataValue> {
    let texts = texts.into_iter();
    texts.map(|text| DataValue::new(update(text))).collect()
}

/// The answer, and the one to the same call again.
async fn twice(values: Vec<DataValue>, limit: usize) -> (Vec<Value>, Reply) {
    let caller = Caller::local(giving(values).stored_output(limit));
    let caller = call(&caller, "one");
    let first = caller.send(&text(false)).await.frames();
    (first, caller.send(&text(false)).await)
}

#[tokio::test]
async fn test_repeated_empty_text_updates_do_not_accumulate() {
    let texts = std::iter::once("start").chain(std::iter::repeat_n("", 10_000));
    let (sent, again) = twice(updates(texts), LIMIT).await;
    assert_eq!(sent.len(), 10_001);
    let kept = again.frames();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["data"]["contents"][0]["text"], "start");
}

#[tokio::test]
async fn test_adjacent_text_updates_of_one_message_become_one_frame_of_the_same_size() {
    let texts = ["Hel", "lo", " wörld", " \"quoted\"\n", ""];
    let (sent, again) = twice(updates(texts), LIMIT).await;
    let sent: Vec<&str> = sent
        .iter()
        .map(|frame| frame["data"]["contents"][0]["text"].as_str().unwrap())
        .collect();
    // The merge does not change what the caller got.
    assert_eq!(sent, texts);
    let kept = again.frames();
    assert_eq!(kept.len(), 1);
    let text = &kept[0]["data"]["contents"][0]["text"];
    assert_eq!(text, "Hello wörld \"quoted\"\n");
    // The limit counts the merged frame.
    let size = kept[0].to_string().len();
    let (_, exact) = twice(updates(texts), size).await;
    assert_eq!(exact.frames(), kept);
    let (_, short) = twice(updates(texts), size - 1).await;
    short.assert_only(409, "replay_unavailable");
}

#[tokio::test]
async fn test_frames_that_are_not_plain_appended_text_stay_apart() {
    let with = |contents: Vec<Content>| AgentResponseUpdate {
        contents,
        ..update("")
    };
    let mut cited = Content::text("b");
    cited.annotations = Some(vec![Annotation::citation()]);
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 1);
    let others = [
        DataValue::new(AgentResponseUpdate {
            message_id: Some("message-2".to_owned()),
            ..update("b")
        }),
        DataValue::new(AgentResponseUpdate {
            finish_reason: Some(FinishReason::STOP),
            ..update("b")
        }),
        DataValue::new(AgentResponseUpdate {
            author_name: Some("other".to_owned()),
            ..update("b")
        }),
        DataValue::new(with(vec![
            Content::text("b").with_merge_mode(MergeMode::Replace),
        ])),
        DataValue::new(with(vec![cited])),
        DataValue::new(with(vec![Content::text("b"), Content::text("c")])),
        DataValue::new(with(vec![Content::usage(usage)])),
        DataValue::new("b".to_owned()),
        DataValue::json(json!({"text": "b"})),
    ];
    for other in others {
        let values = [updates(["a"]), vec![other], updates(["c"])].concat();
        let (sent, again) = twice(values, LIMIT).await;
        assert_eq!(sent.len(), 3);
        assert_eq!(again.frames(), sent);
    }
}

#[tokio::test]
async fn test_updates_of_different_executors_stay_apart() {
    let make = || {
        let say = |id: &'static str, text: &'static str| {
            let say = move |message: String, ctx: Context<String, AgentResponseUpdate>| async move {
                ctx.output(update(text));
                if id == "first" {
                    ctx.send(message);
                }
                Ok(())
            };
            Executor::function(id, say).unwrap()
        };
        let (first, second) = (say("first", "a"), say("second", "b"));
        let build = WorkflowBuilder::new(&first)
            .name("two")
            .edge(&first, &second);
        build.output_from([&first, &second]).build().unwrap()
    };
    let host = host(&States::default(), make, text_turn);
    let caller = call(&Caller::local(host), "one");
    let sent = caller.send(&text(false)).await.frames();
    let kept = caller.send(&text(false)).await.frames();
    let ids: Vec<&Value> = kept.iter().map(|frame| &frame["executor_id"]).collect();
    assert_eq!(ids, ["first", "second"]);
    assert_eq!(kept, sent);
}

#[tokio::test]
async fn test_past_the_limit_the_buffer_drops_every_frame_and_stays_empty() {
    let texts = ["small".to_owned(), "x".repeat(512), "small".to_owned()];
    let (sent, again) = twice(texts.map(DataValue::new).to_vec(), 256).await;
    assert_eq!(sent.len(), 3);
    again.assert_only(409, "replay_unavailable");
}
