//! What chat middleware changes in the options holds for the later requests of the run, as in Python. What the loop sets for one
//! request does not.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    ChatContext, ChatOptions, MiddlewareSet, Session, Tool, ToolChoice, ToolMode, from_fn,
};
use agent_framework_testkit::{FakeClient, Play, TestAgent, answer, options, say};
use serde_json::json;

use super::recovery::storing;
use super::{call, gives, with_conversation};

/// Changes the options of the first request.
fn first(change: impl Fn(&mut ChatOptions) + Send + Sync + 'static) -> MiddlewareSet {
    let change = from_fn(move |context: &mut ChatContext, next| {
        if context.request.call.index == 1 {
            change(&mut context.request.options);
        }
        Box::pin(async move { next.run(context).await })
    });
    MiddlewareSet::new().with_chat(change)
}

fn two_rounds() -> FakeClient {
    FakeClient::new([answer(vec![call("1", "work")]), say("done")])
}

#[tokio::test]
async fn each_kind_of_option_stays() {
    let client = two_rounds();
    let mut given = options(&[gives("work", "ok")]);
    given.extra = json!({"keep": 1, "change": 1, "remove": 1})
        .as_object()
        .unwrap()
        .clone();
    given.temperature = Some(0.1);
    let change = first(|options| {
        options.temperature = None;
        options.model = Some("other".to_owned());
        options.conversation_id = Some("theirs".to_owned());
        options.instructions = Some("Be short.".into());
        options.extra.insert("change".to_owned(), 2.into());
        options.extra.insert("new".to_owned(), 3.into());
        options.extra.remove("remove");
    });
    let play = Play::new(&client, given.clone()).middleware(change);
    play.whole().await.unwrap();
    let sent = client.requests().pop().unwrap().options;
    assert_eq!(sent.temperature, None);
    assert_eq!(sent.model.as_deref(), Some("other"));
    assert_eq!(sent.conversation_id.as_deref(), Some("theirs"));
    assert_eq!(sent.instructions, Some("Be short.".into()));
    let extra: JsonMap = json!({"keep": 1, "change": 2, "new": 3})
        .as_object()
        .unwrap()
        .clone();
    assert_eq!(sent.extra, extra);
}

/// A tool that middleware adds can run. One that it takes away cannot, also when the model asks for it.
#[tokio::test]
async fn a_change_of_the_tools_stays() {
    let client = FakeClient::new([
        answer(vec![call("1", "work"), call("2", "added")]),
        say("done"),
    ]);
    let (work, added) = (gives("work", "ok"), gives("added", "ok"));
    let new = added.clone();
    let change = first(move |options| options.tools = vec![new.clone()]);
    let play = Play::new(&client, options(std::slice::from_ref(&work))).middleware(change);
    play.whole().await.unwrap();
    assert_eq!((work.call_count(), added.call_count()), (0, 1));
    let sent = client.requests().pop().unwrap().options;
    let names: Vec<&str> = sent.tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["added"]);
}

/// Tools of the service have no name.
#[tokio::test]
async fn one_tool_of_the_service_goes_alone() {
    let client = two_rounds();
    let service = |kind: &str| Tool::service(json!({"type": kind}).as_object().unwrap().clone());
    let tools = [gives("work", "ok"), service("search"), service("code")];
    let change = first(|options| {
        options.tools.remove(1);
    });
    let play = Play::new(&client, options(&tools)).middleware(change);
    play.whole().await.unwrap();
    let sent = client.requests().pop().unwrap().options.tools;
    assert_eq!(sent.len(), 2);
    assert!(sent[0].is_same(&tools[0]) && sent[1].is_same(&tools[2]));
}

/// `required` is for the first request only. Middleware that changes another option does not bring it back.
#[tokio::test]
async fn what_the_loop_sets_for_one_request_does_not_stay() {
    let client = FakeClient::new([answer(vec![call("1", "work")]), say("done")]);
    let mut given = options(&[gives("work", "ok")]);
    given.tool_choice = Some(ToolChoice::REQUIRED);
    let look = first(|options| options.temperature = Some(0.3));
    let play = Play::new(&client, given).middleware(look);
    play.whole().await.unwrap();
    let modes = client.requests();
    let modes = modes
        .iter()
        .map(|one| one.options.tool_choice.as_ref().map(ToolChoice::mode));
    assert_eq!(modes.collect::<Vec<_>>(), [Some(ToolMode::Required), None]);
}

/// The program said which tools the model may use. That holds also when the model does not have to call one of them any more.
#[tokio::test]
async fn the_allowed_tools_stay_after_a_required_call() {
    let named = ToolChoice::function("work");
    for (given, later) in [
        (
            ToolChoice::REQUIRED.only(["work"]).unwrap(),
            Some(ToolChoice::AUTO.only(["work"]).unwrap()),
        ),
        (
            ToolChoice::REQUIRED.only([""; 0]).unwrap(),
            Some(ToolChoice::AUTO.only([""; 0]).unwrap()),
        ),
        (
            ToolChoice::AUTO.only(["work"]).unwrap(),
            Some(ToolChoice::AUTO.only(["work"]).unwrap()),
        ),
        (named, None),
    ] {
        for is_streamed in [false, true] {
            let client = FakeClient::new([
                answer(vec![call("1", "work")]),
                answer(vec![call("2", "work")]),
                say("done"),
            ]);
            let mut options = options(&[gives("work", "ok"), gives("other", "never")]);
            options.tool_choice = Some(given.clone());
            let play = Play::new(&client, options).config(|config| config.limits.model_calls = 5);
            play.run(is_streamed).await.end.unwrap();
            let requests = client.requests().into_iter();
            let choices: Vec<_> = requests.map(|one| one.options.tool_choice).collect();
            assert_eq!(choices, [Some(given.clone()), later.clone(), later.clone()]);
        }
    }
}

/// The middleware that saves after each call takes the mark of the loop out of the request. The loop still sends only new messages.
#[tokio::test]
async fn the_mark_of_a_saved_answer_stays_with_the_loop() {
    let client = FakeClient::new([
        answer(vec![call("1", "work")]),
        answer(vec![call("2", "work")]),
        say("done"),
    ]);
    let agent = TestAgent::with_history(&client, &[gives("work", "ok")]).each_call();
    let session = Session::new();
    agent.run(&session, ["go"], false).await.end.unwrap();
    let requests = client.requests();
    let lengths = requests.iter().map(|one| one.messages.visible().count());
    assert_eq!(lengths.collect::<Vec<_>>(), [1, 3, 5]);
    assert!(
        requests
            .iter()
            .all(|one| one.options.conversation_id.is_none())
    );
}

/// The service accepted the request before the change turns out to be wrong. So its results do not go there again.
#[tokio::test]
async fn a_wrong_change_sends_no_result_twice() {
    let client = FakeClient::new([
        with_conversation(answer(vec![call("1", "work")]), "resp_1"),
        with_conversation(say("done"), "resp_2"),
        with_conversation(say("too much"), "resp_3"),
    ]);
    let change = from_fn(|context: &mut ChatContext, next| {
        if context.request.call.index == 2 {
            context.request.options.tools.push(gives("work", "other"));
        }
        Box::pin(async move { next.run(context).await })
    });
    let mut agent = TestAgent::new(&storing(client.clone()), &[gives("work", "ok")]);
    agent.middleware = MiddlewareSet::new().with_chat(change);
    let end = agent.run(&Session::new(), ["go"], false).await.end;
    let error = end.unwrap_err().to_string();
    assert!(error.contains("work"), "{error}");
    assert_eq!(client.requests().len(), 2);
}
