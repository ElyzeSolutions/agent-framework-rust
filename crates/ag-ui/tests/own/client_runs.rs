//! One answer with more than one run. Nothing of a run counts for the next one.

use agent_framework_ag_ui::EventConverter;
use agent_framework_core::types::{ChatResponse, ErrorKind};
use agent_framework_core::{AgentExt as _, ChatClient as _, ChatOptions, ChatRequest};
use agent_framework_testkit::{FakeTransport, in_time, tool};
use serde_json::{Value, json};

use super::client::{agent, call, client, sends};

fn start(run: &str) -> Value {
    json!({"type": "RUN_STARTED", "threadId": "t", "runId": run})
}

fn end(run: &str) -> Value {
    json!({"type": "RUN_FINISHED", "threadId": "t", "runId": run})
}

fn note(text: &str) -> Vec<Value> {
    call("c1", &json!({"text": text}).to_string()).to_vec()
}

/// How often the tool `note` ran, and how the run of the agent ended.
async fn play(parts: &[Vec<Value>]) -> (usize, Option<ErrorKind>) {
    let note = tool("note", &["text"], |_| "noted".to_owned());
    let transport = FakeTransport::new()
        .reply(sends(&parts.concat()))
        .reply(sends(&[json!({"type": "RUN_FINISHED"})]));
    let result = in_time(agent(&transport, &note).run("go").into_future()).await;
    (note.call_count(), result.err().map(|error| error.kind()))
}

async fn answer(events: &[Value]) -> ChatResponse {
    let transport = FakeTransport::new().reply(sends(events));
    let request = ChatRequest::new(Vec::new(), ChatOptions::default());
    in_time(client(&transport).respond(request).finish())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_call_runs_only_after_the_end_of_its_own_run() {
    let refused = (0, Some(ErrorKind::ResponseInvalidated));
    let error = || vec![json!({"type": "RUN_ERROR", "message": "no"})];
    let one = || vec![start("one")];
    let two = || vec![start("two")];

    // The end has the id of the run before, or came before the call.
    let late_end = [one(), two(), note("a"), vec![end("one")]];
    assert_eq!(play(&late_end).await, refused);
    let after_end = [one(), vec![end("one")], note("a")];
    assert_eq!(play(&after_end).await, refused);
    let after_error = [one(), error(), note("a")];
    assert_eq!(play(&after_error).await, refused);
    // The next run starts in place of the end.
    let no_end = [one(), note("a"), two(), vec![end("two")]];
    assert_eq!(play(&no_end).await, refused);
    // An error, or a next run without an end, takes back the whole answer.
    let is_cut = [one(), note("a"), vec![end("one")], two()];
    assert_eq!(play(&is_cut).await, refused);
    let taken_back = [one(), note("a"), vec![end("one")], two(), error()];
    assert_eq!(play(&taken_back).await, refused);

    let both = [one(), vec![end("one")], two(), note("a"), vec![end("two")]];
    assert_eq!(play(&both).await, (1, None));
    let no_ids = [note("a"), vec![json!({"type": "RUN_FINISHED"})]];
    assert_eq!(play(&no_ids).await, (1, None));
}

#[test]
fn an_open_call_ends_with_its_run() {
    for name in ["RUN_STARTED", "RUN_FINISHED", "RUN_ERROR"] {
        let mut converter = EventConverter::default();
        let [begin, part, _] = call("c1", "{");
        for event in [begin, json!({ "type": name }), part] {
            converter.convert(event.as_object().unwrap());
        }
        // The late arguments have an id, but they belong to no tool.
        assert_eq!(converter.tool_call_id.as_deref(), Some("c1"), "{name}");
        assert_eq!(converter.tool_name, None, "{name}");
    }
}

/// A server that names no runs, or uses one name again, gives the same ids to different things.
#[tokio::test]
async fn runs_with_the_same_ids_do_not_mix() {
    let said = |text| json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": text});
    let nameless = json!({"type": "RUN_STARTED"});
    for begin in [nameless, start("one")] {
        let finish = json!({"type": "RUN_FINISHED"});
        let mut events = vec![begin.clone(), said("first")];
        events.extend(call("c1", "{\"n\":1}"));
        events.extend([finish.clone(), begin]);
        events.extend(call("c1", "{\"n\":2}"));
        events.extend([said("second"), finish]);
        let answer = answer(&events).await;
        let ids = answer.messages.iter().map(|message| &message.message_id);
        assert_eq!(ids.flatten().collect::<Vec<_>>(), ["m1", "m1"]);
        let texts = answer.messages.iter().map(|message| message.text());
        assert_eq!(texts.collect::<Vec<_>>(), ["first", "second"]);
        let calls = answer.messages.iter().flat_map(|message| {
            let calls = message.contents.iter();
            calls.filter_map(|content| content.as_function_call())
        });
        let numbers = calls.map(|call| call.arguments_map()["n"].clone());
        assert_eq!(numbers.collect::<Vec<_>>(), [json!(1), json!(2)]);
    }
}

#[tokio::test]
async fn the_questions_and_the_reason_are_those_of_the_last_run() {
    let mut asks = end("one");
    asks["outcome"] = json!({"type": "interrupt", "interrupts": [{"id": "q1"}]});
    asks["result"] = json!("half");
    let first = answer(&[start("one"), asks.clone()]).await;
    assert_eq!(
        first.additional_properties["interrupts"],
        json!([{"id": "q1"}])
    );
    assert!(first.finish_reason.is_some());

    let done = answer(&[start("one"), asks.clone(), start("two"), end("two")]).await;
    let cut = answer(&[start("one"), asks, start("two")]).await;
    for (answer, is_ended) in [(done, true), (cut, false)] {
        for name in ["outcome", "interrupts", "interrupt", "result"] {
            assert_eq!(answer.additional_properties.get(name), None, "{name}");
        }
        assert_eq!(answer.finish_reason.is_some(), is_ended);
        assert_eq!(answer.additional_properties["run_id"], "two");
    }
}
