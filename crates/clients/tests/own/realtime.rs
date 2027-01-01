//! Tools in live sessions: the order of the messages, the limits, and the word of the program.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_clients::RealtimeToolClient;
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Role};
use agent_framework_core::{StopToken, Tool, ToolChoice, ToolError, Values};
use agent_framework_media::realtime::{
    AnsweredItem, ClientAction, RealtimeClient as _, RealtimeItem, RealtimeOptions,
    RealtimeRequest, ServerBody, ServerMessage, ServerMessageKind as Kind,
};
use agent_framework_testkit::{failing_tool, in_time, tool};
use futures_util::{StreamExt as _, TryStreamExt as _};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::live::{Service, answer, call, calls, note, open, read, result_of, run};

fn nothing() -> Value {
    json!({"type": "object", "properties": {}})
}

fn say(text: &'static str) -> Tool {
    tool(text, &[], move |_| text.to_owned())
}

/// A tool that works until the test lets it end.
fn waiting(name: &'static str) -> (Tool, Arc<Notify>) {
    let gate = Arc::new(Notify::new());
    let own = Arc::clone(&gate);
    let tool = Tool::with_schema(name, "", nothing(), move |_: JsonMap, _| {
        let gate = Arc::clone(&own);
        async move {
            gate.notified().await;
            name
        }
    });
    (tool, gate)
}

/// A tool that ends in this way.
fn ending(name: &str, end: impl Fn() -> ToolError + Send + Sync + 'static) -> Tool {
    Tool::with_schema(name, "", nothing(), move |_: JsonMap, _| {
        std::future::ready(Err::<String, _>(end()))
    })
}

fn person() -> ServerMessage {
    let item = RealtimeItem::new(vec![Content::text("And now?")]).with_role(Role::USER);
    let item = AnsweredItem {
        item: Some(item),
        ..AnsweredItem::default()
    };
    ServerMessage::new(Kind::ITEM_ADDED, ServerBody::Item(item))
}

/// For each request for an answer: whether the model can use tools.
fn answers_with_tools(service: &Service) -> Vec<bool> {
    let sent = service.sent();
    let options = sent.iter().filter_map(|message| match &message.action {
        ClientAction::Respond(options) => Some(options.tool_choice != Some(ToolChoice::NONE)),
        _ => None,
    });
    options.collect()
}

#[tokio::test]
async fn the_model_answers_after_its_running_answer_and_only_once() {
    let service = Service::saying([
        answer(Kind::RESPONSE_CREATED, "r"),
        calls("r", vec![Content::function_call("a", "one", "{}")]),
        calls("r", vec![Content::function_call("b", "two", "{}")]),
        note("last words"),
        answer(Kind::RESPONSE_DONE, "r"),
    ]);
    let session = open(
        &RealtimeToolClient::new(service.clone()),
        vec![say("one"), say("two")],
    )
    .await;
    let mut messages = session.receive();
    while let Some(message) = in_time(messages.try_next()).await.unwrap() {
        if message.kind == Kind::RESPONSE_DONE {
            // The model still speaks, so nobody asks for its answer.
            assert_eq!(service.log(), ["one", "two"]);
        }
    }
    assert_eq!(service.log(), ["one", "two", "respond"]);
}

#[tokio::test]
async fn an_answer_that_begins_after_the_results_already_knows_them() {
    let service = Service::saying([
        answer(Kind::RESPONSE_CREATED, "r"),
        call("r", "one", "{}"),
        note("the result goes out"),
        answer(Kind::RESPONSE_CREATED, "of the person"),
        answer(Kind::RESPONSE_DONE, "r"),
        answer(Kind::RESPONSE_DONE, "of the person"),
    ]);
    run(&RealtimeToolClient::new(service.clone()), vec![say("one")]).await;
    assert_eq!(service.log(), ["one"]);
}

#[tokio::test]
async fn the_reader_gets_messages_while_a_tool_works() {
    let (slow, gate) = waiting("slow");
    let service = Service::new();
    service.say(call("a", "slow", "{}"));
    service.say(note("sound"));
    let session = open(&RealtimeToolClient::new(service.clone()), vec![slow]).await;
    let mut messages = session.receive();
    in_time(async {
        messages.try_next().await.unwrap();
        let message = messages.try_next().await.unwrap().unwrap();
        assert_eq!(message.id.as_deref(), Some("sound"));
        assert_eq!(service.sent().len(), 0);
        gate.notify_one();
        service.end();
        assert!(messages.next().await.is_none());
    })
    .await;
    assert_eq!(service.log(), ["slow", "respond"]);
}

#[tokio::test]
async fn without_the_switch_one_call_waits_for_the_other() {
    let (first, gate) = waiting("first");
    let second = say("second");
    let service = Service::new();
    service.say(call("a", "first", "{}"));
    service.say(call("b", "second", "{}"));
    service.say(note("sound"));
    let tools = vec![first, second.clone()];
    let session = open(&RealtimeToolClient::new(service.clone()), tools).await;
    let mut messages = session.receive();
    in_time(async {
        for _ in 0..3 {
            messages.try_next().await.unwrap();
        }
        assert_eq!(second.call_count(), 0);
        gate.notify_one();
        service.end();
        assert!(messages.next().await.is_none());
    })
    .await;
    assert_eq!(service.log(), ["first", "second", "respond"]);
}

#[tokio::test]
async fn after_the_last_round_the_model_answers_without_tools() {
    let service = Service::new();
    let client = RealtimeToolClient::new(service.clone());
    let client = client.with_max_rounds(NonZeroU32::MIN);
    let one = say("one");
    let session = open(&client, vec![one.clone()]).await;
    for message in [
        call("a", "one", "{}"),
        call("b", "one", "{}"),
        person(),
        call("c", "one", "{}"),
    ] {
        service.say(message);
    }
    service.end();
    read(session.as_ref()).await;
    assert_eq!(one.call_count(), 2);
    let result = result_of(&service.sent()[2]).unwrap();
    assert!(result.text().contains("no tool calls left"), "{result:?}");
    // The person said something, so the third call had a place again.
    assert_eq!(answers_with_tools(&service), [true, false, true]);
}

#[tokio::test]
async fn several_calls_of_one_answer_are_one_round() {
    let service = Service::saying([
        calls("r", vec![Content::function_call("a", "one", "{}")]),
        calls("r", vec![Content::function_call("b", "one", "{}")]),
    ]);
    let client = RealtimeToolClient::new(service.clone()).with_max_rounds(NonZeroU32::MIN);
    let one = say("one");
    run(&client, vec![one.clone()]).await;
    assert_eq!(one.call_count(), 2);
}

#[tokio::test]
async fn after_too_many_failures_the_model_answers_without_tools() {
    let ids = ["a", "b", "c"];
    let service = Service::saying(ids.map(|id| call(id, "broken", "{}")));
    let client = RealtimeToolClient::new(service.clone());
    let client = client.with_max_failed_rounds(NonZeroU32::new(2).unwrap());
    let broken = failing_tool("broken", "no");
    let received = run(&client, vec![broken.clone()]).await;
    // A failed tool does not end the talk with the person.
    assert!(received.iter().all(Result::is_ok));
    assert_eq!(broken.call_count(), 2);
    assert_eq!(answers_with_tools(&service).last(), Some(&false));
}

#[tokio::test]
async fn a_tool_can_ask_for_the_answer() {
    let service = Service::saying([call("a", "enough", "{}"), call("b", "enough", "{}")]);
    let enough = Tool::with_schema(
        "enough",
        "",
        nothing(),
        |_: JsonMap, context: agent_framework_core::ToolContext| {
            context.control.answer_now();
            std::future::ready("enough")
        },
    );
    run(
        &RealtimeToolClient::new(service.clone()),
        vec![enough.clone()],
    )
    .await;
    assert_eq!(enough.call_count(), 1);
    assert_eq!(answers_with_tools(&service).last(), Some(&false));
}

#[tokio::test]
async fn a_call_that_needs_an_approval_goes_to_the_program() {
    let service = Service::saying([
        call("a", "one", "{}"),
        call("b", "guarded", "{}"),
        note("later"),
    ]);
    let guarded = say("guarded").needs_approval();
    let tools = vec![say("one"), guarded.clone()];
    let session = open(&RealtimeToolClient::new(service.clone()), tools).await;
    assert_eq!(read(session.as_ref()).await.len(), 2);
    assert_eq!(guarded.call_count(), 0);
    // The other tool gave its result, and the program says when the model answers.
    assert_eq!(service.log(), ["one", "respond"]);
    let rest = read(session.as_ref()).await;
    assert_eq!(rest[0].as_ref().unwrap().id.as_deref(), Some("later"));
}

#[tokio::test]
async fn a_tool_that_needs_a_person_shows_its_question() {
    let service = Service::saying([call("a", "sign_in", "{}"), note("later")]);
    let question = || ToolError::NeedsInput(vec![Content::text("Please sign in")]);
    let tools = vec![ending("sign_in", question)];
    let received = run(&RealtimeToolClient::new(service.clone()), tools).await;
    let last = received.last().unwrap().as_ref().unwrap();
    assert_eq!(last.kind.as_str(), RealtimeToolClient::NEEDS_INPUT);
    let ServerBody::Item(item) = &last.body else {
        panic!("{last:?}");
    };
    let contents = &item.item.as_ref().unwrap().contents;
    assert_eq!(contents[0].as_text(), Some("Please sign in"));
    assert_eq!(service.sent().len(), 0);
}

#[tokio::test]
async fn a_tool_that_ends_the_run_can_have_a_result() {
    let service = Service::saying([call("a", "bye", "{}"), note("later")]);
    let bye = ending("bye", || {
        ToolError::EndRun(Some(vec![Content::text("Good bye")]))
    });
    let received = run(&RealtimeToolClient::new(service.clone()), vec![bye]).await;
    assert_eq!(received.len(), 1);
    assert_eq!(service.log(), ["Good bye"]);
}

#[tokio::test]
async fn an_abort_ends_the_reader_with_the_error() {
    let service = Service::saying([call("a", "unsafe", "{}"), note("later")]);
    let stop = || ToolError::Abort(Error::new(ErrorKind::ToolExecution, "unsafe"));
    let tools = vec![ending("unsafe", stop)];
    let received = run(&RealtimeToolClient::new(service.clone()), tools).await;
    received.last().unwrap().as_ref().unwrap_err();
    assert_eq!(service.sent().len(), 0);
}

#[tokio::test]
async fn a_tool_that_panics_or_gets_wrong_arguments_is_a_failed_tool() {
    let service = Service::saying([
        call("a", "panics", "{}"),
        call("b", "typed", "{}"),
        call("c", "typed", "no json"),
    ]);
    let panics = tool("panics", &[], |_| panic!("no"));
    let typed = tool("typed", &["city"], |_| "never".to_owned());
    run(
        &RealtimeToolClient::new(service.clone()),
        vec![panics, typed.clone()],
    )
    .await;
    let bad = "Error: Argument parsing failed.";
    let results = service.sent();
    let results = results.iter().filter_map(result_of);
    let results: Vec<_> = results.map(|result| result.text().to_owned()).collect();
    assert_eq!(results, ["Error: Function failed.", bad, bad]);
    assert_eq!(typed.call_count(), 0);
}

#[tokio::test]
async fn a_tool_knows_the_values_of_the_session() {
    #[derive(Clone)]
    struct Person(&'static str);
    let service = Service::saying([call("a", "who", "{}")]);
    let who = Tool::with_schema(
        "who",
        "",
        nothing(),
        |_: JsonMap, context: agent_framework_core::ToolContext| {
            let person = context.values.get::<Person>().map(|person| person.0);
            std::future::ready(format!("{} {}", person.unwrap(), context.call_id))
        },
    );
    let mut request = RealtimeRequest::new(RealtimeOptions {
        tools: Some(vec![who]),
        ..RealtimeOptions::default()
    });
    request.call.values = Values::new().with(Person("a guest"));
    let client = RealtimeToolClient::new(service.clone());
    read(client.open(request).await.unwrap().as_ref()).await;
    assert_eq!(service.log(), ["a guest a", "respond"]);
}

#[tokio::test]
async fn a_broken_connection_and_a_stop_end_the_tools() {
    for by_stop in [false, true] {
        let (slow, _gate) = waiting("slow");
        let service = Service::new();
        service.say(call("a", "slow", "{}"));
        let stop = StopToken::new();
        let mut request = RealtimeRequest::new(RealtimeOptions {
            tools: Some(vec![slow]),
            ..RealtimeOptions::default()
        });
        request.call.stop = stop.clone();
        let client = RealtimeToolClient::new(service.clone());
        let session = client.open(request).await.unwrap();
        let mut messages = session.receive();
        in_time(messages.try_next()).await.unwrap();
        let (end, ()) = in_time(async {
            tokio::join!(messages.try_next(), async {
                tokio::time::sleep(Duration::from_millis(5)).await;
                if by_stop {
                    stop.stop("the person left");
                } else {
                    service.fail(Error::new(ErrorKind::ChatClient, "broken"));
                }
            })
        })
        .await;
        end.unwrap_err();
        assert_eq!(service.sent().len(), 0);
    }
}

/// One good tool does not hide the broken one beside it.
#[tokio::test]
async fn a_round_with_a_failure_is_a_failed_round() {
    for names in [["broken", "good"], ["good", "broken"]] {
        let rounds = ["a", "b", "c"].map(|id| {
            let call = |name| Content::function_call(format!("{id}-{name}"), name, "{}");
            calls(id, names.map(call).into())
        });
        let service = Service::saying(rounds);
        let client = RealtimeToolClient::new(service.clone());
        let client = client.with_max_failed_rounds(NonZeroU32::new(2).unwrap());
        let broken = failing_tool("broken", "no");
        run(&client, vec![broken.clone(), say("good")]).await;
        assert_eq!(broken.call_count(), 2, "{names:?}");
        assert_eq!(
            answers_with_tools(&service).last(),
            Some(&false),
            "{names:?}"
        );
    }
}

/// A program can read a session in parts. The model must not get new rounds with each of them.
#[tokio::test]
async fn a_new_reader_goes_on_with_the_counts() {
    let service = Service::new();
    let client = RealtimeToolClient::new(service.clone()).with_max_rounds(NonZeroU32::MIN);
    let one = say("one");
    let session = open(&client, vec![one.clone()]).await;
    service.say(call("a", "one", "{}"));
    service.say(note("sound"));
    service.say(note("sound"));
    let first = in_time(session.receive().take(3).collect::<Vec<_>>()).await;
    assert_eq!(first.len(), 3);
    service.say(call("b", "one", "{}"));
    service.end();
    read(session.as_ref()).await;
    assert_eq!(one.call_count(), 1);
}
