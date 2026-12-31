//! The pages that a tool found, on the last text of the workflow.

use serde_json::{Value, json};

use crate::support::cites::pages;
use crate::support::flows::{FlowCaller, Flows, calls_of, decision, flow, result, says, texts};
use crate::support::graphs::{
    FINAL, Pages, Shape, citing, counted, ordered, pausing, say, tool_message,
};
use crate::support::{Reply, of_type};
use agent_framework_workflows::DataValue;

const ADDED: &str = "response.output_text.annotation.added";
const DONE: &str = "response.content_part.done";

/// The annotations of the events in a stream.
fn sent(reply: &Reply) -> Vec<Value> {
    if !reply.is_stream() {
        return Vec::new();
    }
    let events = reply.events_of(ADDED).into_iter();
    events.map(|event| event["annotation"].clone()).collect()
}

fn notes(reply: &Reply) -> Vec<Value> {
    let parts = reply.parts().into_iter();
    parts.map(|part| part["annotations"].clone()).collect()
}

#[tokio::test]
async fn test_native_workflow_attaches_tool_sources_only_to_final_answer() {
    for store in [false, true] {
        let caller = counted(|| citing(Some(FINAL)).build().unwrap()).caller();
        let reply = caller.send("1", json!({"store": store})).await;
        assert_eq!(texts(&reply.complete()), ["Checking.", FINAL]);
        assert_eq!(notes(&reply), [json!([]), json!(pages(FINAL))]);
        assert!(!reply.body.contains("_foundry_pending_url_citations"));
    }
}

#[tokio::test]
async fn test_native_workflow_streams_final_sources_consistently() {
    let caller = counted(|| citing(Some(FINAL)).build().unwrap()).caller();
    let reply = caller
        .send("1", json!({"store": false, "stream": true}))
        .await;
    let expected = pages(FINAL);
    assert_eq!(sent(&reply), expected);
    let done = reply.events_of(DONE).into_iter();
    let done: Vec<_> = done
        .map(|event| event["part"]["annotations"].clone())
        .collect();
    assert_eq!(done, [json!([]), json!(expected)]);
    assert_eq!(notes(&reply)[1], json!(expected));
}

#[tokio::test]
async fn test_terminal_output_receives_sources_in_either_event_order() {
    let shapes = [
        Shape::Message,
        Shape::Chunks,
        Shape::Compound,
        Shape::EmptyPart,
    ];
    for shape in shapes {
        for case in 0..8 {
            let [output_first, stream, store] = [1, 2, 4].map(|bit| case & bit != 0);
            let caller = counted(move || ordered(output_first, shape)).caller();
            let more = json!({"store": store, "stream": stream});
            let reply = caller.send("1", more).await;
            assert_ordered(&reply, output_first);
            if store {
                assert_eq!(
                    caller.stored(&reply.id()).await["output"],
                    reply.answer()["output"]
                );
            }
        }
    }
}

fn assert_ordered(reply: &Reply, output_first: bool) {
    let messages = reply.output_of("message");
    let mut order = messages.iter().map(|it| it["content"][0]["text"].clone());
    let mut expected = [FINAL, "Checking."];
    if !output_first {
        expected.reverse();
    }
    assert!(order.by_ref().eq(expected));
    let last = messages.iter().find(|it| it["content"][0]["text"] == FINAL);
    let last = last.unwrap();
    assert_eq!(last["content"][0]["annotations"], json!(pages(FINAL)));
    assert_eq!(reply.part("Checking.")["annotations"], json!([]));
    if !reply.is_stream() {
        return;
    }
    assert_eq!(sent(reply), pages(FINAL));
    let events = reply.events();
    let added = events
        .iter()
        .rposition(|event| event["type"] == ADDED)
        .unwrap();
    let done = events
        .iter()
        .position(|event| event["type"] == DONE && event["item_id"] == last["id"]);
    let done = done.unwrap();
    assert!(added < done);
    assert_eq!(events[done]["part"]["annotations"], json!(pages(FINAL)));
    let ids = of_type(&events, ADDED).into_iter();
    assert!(
        ids.map(|event| event["item_id"].clone())
            .all(|id| id == last["id"])
    );
}

#[tokio::test]
async fn test_final_text_receives_sources_before_later_structured_output() {
    for (stream, store) in [(false, false), (false, true), (true, false), (true, true)] {
        let flows = Flows::new(|| {
            let values = vec![
                DataValue::new(tool_message("call_1")),
                DataValue::new(say(FINAL)),
                DataValue::new(json!({"result": "complete"})),
            ];
            flow(&says(values, false))
        });
        let more = json!({"store": store, "stream": stream});
        let reply = flows.caller().send("go", more).await;
        let expected = ["function_call_output", "message", "structured_outputs"];
        let output = reply.output();
        assert_eq!(crate::support::types(&output), expected);
        assert_eq!(output[2]["output"], json!({"result": "complete"}));
        assert_eq!(notes(&reply), [json!(pages(FINAL))]);
        if stream {
            assert_eq!(sent(&reply), pages(FINAL));
            let added = reply.events_of("response.output_item.added").into_iter();
            let added: Vec<_> = added.map(|event| event["item"]["type"].clone()).collect();
            assert_eq!(added, expected);
        }
    }
}

/// Says yes to the question of [`pausing`].
pub(super) fn yes(reply: &Reply, is_approval: bool) -> Vec<Value> {
    if is_approval {
        return vec![decision(&reply.question(), true)];
    }
    vec![result(&calls_of(reply)[0], "true")]
}

#[tokio::test]
async fn test_paused_workflow_preserves_sources_for_exact_continuation() {
    for case in 0..8 {
        let [stream, is_approval, is_named] = [1, 2, 4].map(|bit| case & bit != 0);
        let flows = Flows::new(move || flow(&pausing(is_approval, Pages::Two)));
        let caller = flows.caller();
        let talk = Talk {
            caller: caller.clone(),
            name: is_named.then_some("conv_cited"),
            stream,
        };
        let first = talk.start("cited").await;
        assert_eq!(texts(&first.complete()), ["Checking."]);
        assert_eq!(notes(&first), [json!([])]);
        assert!(sent(&first).is_empty());
        assert_eq!(
            caller.stored(&first.id()).await["output"],
            first.answer()["output"]
        );
        let reply = yes(&first, is_approval);

        let foreign = Talk {
            caller: caller.as_user("other"),
            ..talk.clone()
        };
        let wrong = foreign.next(reply.clone(), &first).await;
        assert_eq!(wrong.answer()["status"], "failed");
        assert_eq!(wrong.answer()["output"], json!([]));

        let other = Talk {
            name: is_named.then_some("conv_plain"),
            ..talk.clone()
        };
        let plain = other.start("uncited").await;
        let plain = other.next(yes(&plain, is_approval), &plain).await;
        assert_eq!(texts(&plain.complete()), [FINAL]);
        assert_eq!(notes(&plain), [json!([])]);

        let last = talk.next(reply, &first).await;
        assert_eq!(texts(&last.complete()), [FINAL]);
        assert_eq!(notes(&last), [json!(pages(FINAL))]);
        let expected = if stream { pages(FINAL) } else { vec![] };
        assert_eq!(sent(&last), expected);
    }
}

/// Turns that belong together by the name of the conversation, or by the answer before.
#[derive(Clone)]
struct Talk {
    caller: FlowCaller,
    name: Option<&'static str>,
    stream: bool,
}

impl Talk {
    async fn start(&self, text: &str) -> Reply {
        self.send(json!(text), None).await
    }

    async fn next(&self, input: Vec<Value>, before: &Reply) -> Reply {
        self.send(json!(input), Some(before)).await
    }

    async fn send(&self, input: Value, before: Option<&Reply>) -> Reply {
        let mut more = json!({"stream": self.stream});
        match (self.name, before) {
            (Some(name), _) => more["conversation"] = json!(name),
            (None, Some(before)) => more["previous_response_id"] = json!(before.id()),
            (None, None) => {}
        }
        self.caller.send(input, more).await
    }
}

#[tokio::test]
async fn test_paused_workflow_source_limits_survive_continuation() {
    for (sources, count) in [(Pages::Many, 100), (Pages::Large, 3)] {
        let caller = Flows::new(move || flow(&pausing(false, sources))).caller();
        let first = caller.say("cited").await;
        let last = caller.follow(yes(&first, false), &first).await;
        let notes = last.parts().remove(0)["annotations"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(notes.len(), count);
        let size = |note: &Value| {
            let field = |name: &str| note[name].as_str().unwrap().len();
            field("url") + field("title")
        };
        assert!(notes.iter().map(size).sum::<usize>() <= 64 * 1024);
    }
}

#[tokio::test]
async fn test_native_workflow_discards_sources_without_a_final_answer() {
    let flows = counted(|| citing(None).build().unwrap());
    let reply = flows.caller().say("1").await;
    assert_eq!(notes(&reply), [json!([])]);
    let record = flows.states.record(&reply.id()).await.unwrap();
    assert_eq!(record["status"], "completed");
    let saved = json!(record).to_string();
    assert!(!saved.contains("_foundry_pending_url_citations"));
}

#[tokio::test]
async fn test_native_workflow_does_not_cite_terminal_intermediate_output() {
    let caller = counted(|| {
        let build = citing(Some(FINAL)).intermediate_from_all();
        build.build().unwrap()
    });
    let reply = caller.caller().send("1", json!({"store": false})).await;
    assert_eq!(texts(&reply.complete()), ["Checking.", FINAL]);
    assert_eq!(notes(&reply), [json!([]), json!([])]);
}
