//! A tool tells how far it is, and the reader of the run sees it while the tool works.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ErrorKind, JsonMap, Message, Role, ToolProgress};
use agent_framework_core::{Delivery, Progress, Session, StopToken, Tool, ToolContext, keys};
use agent_framework_engine::{HistoryOwner, LoopStream};
use agent_framework_testkit::{
    FakeAgent, FakeClient, Play, answer, contents, in_time, options, restored, results, say,
};
use futures_util::StreamExt as _;
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{call, gives};

/// Tells its steps. Before each one it waits for the test.
fn steps(name: &str, count: usize) -> (Tool, Arc<Notify>) {
    let next = Arc::new(Notify::new());
    let signal = Arc::clone(&next);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema(name, "", schema, move |_: JsonMap, context: ToolContext| {
        let signal = Arc::clone(&signal);
        async move {
            for step in 1..=count {
                signal.notified().await;
                context.progress.report(step);
            }
            signal.notified().await;
            "real"
        }
    });
    (tool, next)
}

/// Tells one step and ends.
fn says_one(name: &str) -> Tool {
    let schema = json!({"type": "object"});
    Tool::with_schema(name, "", schema, |_: JsonMap, context: ToolContext| {
        context.progress.report("here");
        std::future::ready("real")
    })
}

/// The next update must be a progress, with nothing else in it.
async fn next(stream: &mut LoopStream) -> ToolProgress {
    let update = in_time(stream.next()).await.unwrap().unwrap();
    assert!(update.contents.is_empty(), "{update:?}");
    update.progress.unwrap()
}

fn seen(progress: &ToolProgress) -> (&str, Value) {
    (&progress.call_id, progress.value.clone())
}

#[tokio::test]
async fn the_reader_sees_each_step_while_the_tool_works() {
    let (tool, go) = steps("work", 2);
    let client = FakeClient::new([answer(vec![call("1", "work")]), say("done")]);
    let session = Session::new();
    let play = Play::new(&client, options(&[tool])).session(&session);
    let mut stream = play.open(Delivery::Streamed).unwrap();
    let first = in_time(stream.next()).await.unwrap().unwrap();
    let id = first.contents[0].as_function_call().unwrap().id.clone();
    for step in 1..=2 {
        go.notify_one();
        let progress = next(&mut stream).await;
        assert_eq!(seen(&progress), ("1", json!(step)));
        assert_eq!(Some(progress.id), id);
    }
    go.notify_one();
    let result = in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(result.progress, None);
    assert_eq!(result.contents[0].type_name(), "function_result");
    let answer = in_time(stream.finish()).await.unwrap();

    let request = client.requests().pop().unwrap();
    assert_eq!(results(request.messages.visible()), [("1", "real")]);
    let made = contents(&answer.response.messages);
    assert_eq!(made.len(), 3, "a call, a result and a text: {made:?}");
    assert!(!json!(session).to_string().contains("progress"));
}

/// Nobody reads while the tools work. They end, and then the reader gets the newest value of each one, before the results.
#[tokio::test]
async fn a_slow_reader_stops_no_tool_and_gets_the_last_value() {
    let ended = Arc::new(Notify::new());
    let fast = |name: &str| {
        let ended = Arc::clone(&ended);
        let schema = json!({"type": "object"});
        Tool::with_schema(name, "", schema, move |_: JsonMap, context: ToolContext| {
            let ended = Arc::clone(&ended);
            async move {
                for step in 1..=1_000 {
                    context.progress.report(step);
                    tokio::task::yield_now().await;
                }
                ended.notify_one();
                "real"
            }
        })
    };
    let first = says_one("first");
    let calls = vec![call("1", "first"), call("2", "fast"), call("3", "other")];
    let client = FakeClient::new([answer(calls), say("done")]);
    let tools = [first, fast("fast"), fast("other")];
    let mut stream = Play::new(&client, options(&tools))
        .open(Delivery::Streamed)
        .unwrap();
    in_time(stream.next()).await.unwrap().unwrap();
    // This read starts the tools. The next one is only after their end.
    let progress = next(&mut stream).await;
    in_time(ended.notified()).await;
    let mut last = vec![progress];
    let result = loop {
        let update = in_time(stream.next()).await.unwrap().unwrap();
        match update.progress {
            Some(progress) => last.push(progress),
            None => break update,
        }
    };
    assert_eq!(result.contents.len(), 3);
    assert!(last.len() < 20, "only the newest values: {}", last.len());
    for (call_id, value) in [
        ("1", json!("here")),
        ("2", json!(1_000)),
        ("3", json!(1_000)),
    ] {
        let own = last.iter().rfind(|one| one.call_id == call_id).unwrap();
        assert_eq!(own.value, value);
    }
}

/// The values come in the order in which the tools told them, also when a tool must wait for the others.
#[tokio::test]
async fn tools_that_run_together_keep_their_order() {
    let (one, go_one) = steps("one", 2);
    let (two, go_two) = steps("two", 2);
    let (alone, go_alone) = steps("alone", 1);
    let calls = vec![call("1", "one"), call("2", "two"), call("3", "alone")];
    let client = FakeClient::new([answer(calls), say("done")]);
    let tools = [one, two, alone.exclusive()];
    let mut stream = Play::new(&client, options(&tools))
        .open(Delivery::Streamed)
        .unwrap();
    in_time(stream.next()).await.unwrap().unwrap();
    let mut order = Vec::new();
    for go in [&go_two, &go_one, &go_one, &go_two] {
        go.notify_one();
        let progress = next(&mut stream).await;
        order.push((progress.call_id, progress.value));
    }
    let expected = [("2", 1), ("1", 1), ("1", 2), ("2", 2)];
    let expected = expected.map(|(id, step)| (id.to_owned(), json!(step)));
    assert_eq!(order, expected);
    go_one.notify_one();
    go_two.notify_one();
    go_alone.notify_one();
    assert_eq!(seen(&next(&mut stream).await), ("3", json!(1)));
    go_alone.notify_one();
    in_time(stream.finish()).await.unwrap();
}

/// A part of the tool can live on. What it says about the finished call must not come beside a later step of the run.
#[tokio::test]
async fn a_finished_call_tells_nothing_more() {
    let kept: Arc<Mutex<Option<Progress>>> = Arc::default();
    let place = Arc::clone(&kept);
    let schema = json!({"type": "object"});
    let leaks = Tool::with_schema(
        "leaks",
        "",
        schema,
        move |_: JsonMap, context: ToolContext| {
            *place.lock().unwrap() = Some(context.progress);
            std::future::ready("real")
        },
    );
    let (after, go) = steps("after", 1);
    let calls = vec![call("1", "leaks"), call("2", "after")];
    let client = FakeClient::new([answer(calls), say("done")]);
    let tools = [leaks, after.exclusive()];
    let mut stream = Play::new(&client, options(&tools))
        .open(Delivery::Streamed)
        .unwrap();
    in_time(stream.next()).await.unwrap().unwrap();
    go.notify_one();
    assert_eq!(seen(&next(&mut stream).await), ("2", json!(1)));
    let leaked = kept.lock().unwrap().take().unwrap();
    leaked.report("too late");
    go.notify_one();
    let update = in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(update.progress, None);
    in_time(stream.finish()).await.unwrap();
}

#[tokio::test]
async fn a_tool_that_a_person_approved_tells_its_steps_too() {
    let client = FakeClient::new([answer(vec![call("1", "work")]), say("done")]);
    let agent = FakeAgent::new(&client, &[says_one("work").needs_approval()]);
    let session = Session::new();
    let paused = agent.play("go", &session, true).await;
    let yes = paused.requests()[0].to_approval_response(true).unwrap();
    let input = vec![Message::new(Role::USER, vec![yes])];
    let played = agent.play(input, &restored(&session), true).await;
    assert_eq!(played.response().text(), "done");
    let updates = &played.updates;
    let place = updates.iter().position(|one| one.progress.is_some());
    let place = place.unwrap();
    assert_eq!(
        seen(updates[place].progress.as_ref().unwrap()),
        ("1", json!("here"))
    );
    assert_eq!(
        updates[place + 1].contents[0].type_name(),
        "function_result"
    );
}

/// Without a reader of updates nothing waits and nothing is kept.
#[tokio::test]
async fn a_whole_answer_ignores_the_steps() {
    let (tool, go) = steps("work", 1);
    let client = FakeClient::new([answer(vec![call("1", "work")]), say("done")]);
    let play = Play::new(&client, options(&[tool]));
    let (end, ()) = tokio::join!(play.whole(), async {
        go.notify_one();
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        go.notify_one();
    });
    assert_eq!(end.unwrap().response.text(), "done");
}

#[tokio::test]
async fn a_stop_and_a_drop_work_while_a_tool_tells_its_steps() {
    // The reader has a step, and then somebody stops the run.
    let stop = StopToken::new();
    let token = stop.clone();
    let (tool, go) = steps("work", 5);
    let client = FakeClient::new([answer(vec![call("1", "work")])]);
    let play = Play::new(&client, options(&[tool])).request(|request| request.stop = token);
    let mut stream = play.open(Delivery::Streamed).unwrap();
    in_time(stream.next()).await.unwrap().unwrap();
    go.notify_one();
    next(&mut stream).await;
    stop.stop("enough");
    let error = in_time(stream.finish()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);

    // The fast tool has ended. A reader that leaves at the step of the slow one loses no result.
    let (tool, go) = steps("work", 5);
    let calls = vec![call("1", "fast"), call("2", "work")];
    let client = FakeClient::new([answer(calls)]);
    let session = Session::new();
    let play = Play::new(&client, options(&[gives("fast", "real"), tool])).session(&session);
    let play = play.request(|request| request.history = HistoryOwner::Program);
    let mut stream = play.open(Delivery::Streamed).unwrap();
    in_time(stream.next()).await.unwrap().unwrap();
    for _ in 0..3 {
        go.notify_one();
        next(&mut stream).await;
    }
    drop(stream);
    let state = session.state().unwrap();
    assert_eq!(
        state[keys::OPEN_BATCH]["calls"][0]["results"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
