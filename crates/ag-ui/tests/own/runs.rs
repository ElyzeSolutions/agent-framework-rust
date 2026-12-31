//! What stays when a run ends too early, and what only the server may write.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, ConversationKeeper, Event, EventStream, MemorySnapshots, RequestFacts,
};
use agent_framework_core::types::{Error, JsonMap};
use agent_framework_core::{StopToken, Tool};
use agent_framework_testkit::{FakeClient, Reply, in_time};
use futures_util::StreamExt as _;

use crate::support::*;

/// Reads until an event of this type.
async fn read_until(stream: &mut EventStream, wanted: &str) {
    in_time(async {
        while let Some(event) = stream.next().await {
            if as_json(event.expect("an event"))["type"] == wanted {
                return;
            }
        }
        panic!("no event {wanted}");
    })
    .await;
}

/// Waits until the work behind a stream has ended.
async fn until(is_done: impl Fn() -> bool) {
    in_time(async {
        while !is_done() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await;
}

/// A model that says one word, and then nothing for ever.
fn silent() -> FakeClient {
    let Reply::Updates(updates) = says("Wait") else {
        panic!("the helper gives updates");
    };
    FakeClient::new([Reply::Silent(updates)])
}

#[tokio::test]
async fn a_reader_that_goes_away_ends_the_model_call() {
    let client = silent();
    let agent = screen(&client, NO_TOOLS);
    let mut stream = agent.run(run_input(&user("Hello")), RequestFacts::new());
    read_until(&mut stream, "TEXT_MESSAGE_CONTENT").await;
    assert_eq!(client.open_requests(), 1);
    drop(stream);
    until(|| client.open_requests() == 0).await;
}

#[tokio::test]
async fn a_stop_ends_the_run_and_is_no_success() {
    let client = silent();
    let agent = screen(&client, NO_TOOLS);
    let stop = StopToken::new();
    let context = RequestFacts::new().stop(stop.clone());
    let mut stream = agent.run(run_input(&user("Hello")), context);
    read_until(&mut stream, "TEXT_MESSAGE_CONTENT").await;
    stop.stop("the person left");
    let rest: Vec<Result<Event, Error>> = in_time(stream.collect()).await;
    let is_finished = |event: &Result<Event, Error>| {
        let event = event.as_ref().ok();
        event.is_some_and(|event| as_json(event.clone())["type"] == "RUN_FINISHED")
    };
    assert!(!rest.iter().any(is_finished), "{rest:?}");
    assert!(rest.last().is_some_and(Result::is_err), "{rest:?}");
    assert_eq!(client.open_requests(), 0);
}

/// The reader goes away while an approved tool works. Nobody knows if it has paid, so it must not pay again.
#[tokio::test]
async fn a_cut_approved_tool_does_not_run_again() {
    let calls = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&calls);
    let schema = json!({"type": "object", "properties": {}});
    let pay = Tool::with_schema("pay", "", schema, move |_: JsonMap, _| {
        counter.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<String>()
    });
    let client = FakeClient::new([calls_pay(), says("Done")]);
    let agent = screen(&client, pay.needs_approval());
    let events = play(&agent, &user_in("thread", "Pay")).await;
    let question = interrupts_in(&events)[0]["id"].clone();

    let yes = answer_in("thread", &question, &json!({"approved": true}));
    let mut stream = agent.run(run_input(&yes), RequestFacts::new());
    in_time(async {
        tokio::select! {
            () = async { while stream.next().await.is_some() {} } => panic!("the tool never ends"),
            () = until(|| calls.load(Ordering::SeqCst) == 1) => {}
        }
    })
    .await;
    drop(stream);

    let id = question.as_str().unwrap();
    until(|| agent.approvals().find_open(&at("thread"), id).is_none()).await;
    let (events, _) = in_time(try_play(&agent, &yes, RequestFacts::new())).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "{events}");
}

fn calls_pay() -> Reply {
    calls("pay", "call-1", json!({}))
}

/// The program chooses the name of such a record, so nothing but its form shows what it is.
#[tokio::test]
async fn a_screen_cannot_change_a_record_that_the_start_of_the_conversation_wrote() {
    let seen = Arc::new(Mutex::new(Value::Null));
    let log = Arc::clone(&seen);
    let agent = Acting::new(move |request, _| {
        *log.lock().unwrap() = request.session.unwrap().state().unwrap().into();
        async { Ok(()) }
    });
    let options = AgUiOptions::new()
        .conversation(ConversationKeeper::Service)
        .snapshots(MemorySnapshots::new())
        .start_conversation(|session| {
            session.set("our_record", json!({"rules": [], "level": 1}));
            Box::pin(async { Ok(()) })
        });
    let agent = AgUiAgent::with_options(agent, options);
    let mut input = user_in("thread", "Hello");
    input["state"] = json!({"our_record": {"level": 9}, "own": 1});
    play_as(&agent, &input, RequestFacts::scoped("anna")).await;
    let state = seen.lock().unwrap().take();
    assert_eq!(state["our_record"], json!({"rules": [], "level": 1}));
    assert_eq!(state["own"], 1);
}

/// `_` at the start is the sign for names of the framework.
#[tokio::test]
async fn a_screen_cannot_write_private_names() {
    let seen = Arc::new(Mutex::new(Value::Null));
    let log = Arc::clone(&seen);
    let agent = Acting::new(move |request, _| {
        *log.lock().unwrap() = request.session.unwrap().state().unwrap().into();
        async { Ok(()) }
    });
    let mut input = user_in("thread", "Hello");
    input["state"] = json!({"_agent_framework_anything": 1, "own": 1});
    play(&AgUiAgent::new(agent), &input).await;
    assert_eq!(seen.lock().unwrap().take(), json!({"own": 1}));
}

/// The model wants two calls. The program has no tool with the second name.
#[tokio::test]
async fn a_yes_for_a_tool_that_is_away_waits_until_it_is_back() {
    let ran = Ran::new();
    let approvals = Arc::default();
    let with = |tool: Option<Tool>, client: &FakeClient| {
        let agent = Arc::new(chat_agent(client, tool));
        AgUiAgent::with_approvals(agent, AgUiOptions::new(), Arc::clone(&approvals))
    };
    let here = with(
        Some(ran.guarded("pay", &[], "paid")),
        &FakeClient::new([calls_pay(), says("Done")]),
    );
    let events = play(&here, &user_in("thread", "Pay")).await;
    let question = interrupts_in(&events)[0]["id"].clone();
    let yes = answer_in("thread", &question, &json!({"approved": true}));

    let away = with(None, &FakeClient::default());
    let events = play(&away, &yes).await;
    assert_eq!(codes(&events), json!(["APPROVAL_TOOL_UNAVAILABLE"]));
    assert!(waits(&here, "thread", &question));

    no_error(&play(&here, &yes).await);
    assert_eq!(ran.all(), ["pay"]);
}
