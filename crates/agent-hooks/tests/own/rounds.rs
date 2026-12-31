//! A loop behind the hooks. What waits for `output` is history for the next round, and for nobody else.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ChatResponse, Message};
use agent_framework_core::{
    AgentContext as AgentCall, AgentExt, MiddlewareSet, Session, from_fn, keys,
};
use agent_framework_harness::looping::{AgentLoop, LoopRound};
use agent_framework_testkit::{
    Decision, FakeClient, broken_pair, checks_output, describe, recorded_results, saved_history,
    say,
};

use crate::guards::{Allow, deny};
use crate::runs::{Weather, asks, asks_weather, hooks, play};

/// Three rounds that all begin with the same words. The loop writes no notes about the rounds before.
fn three_rounds() -> AgentLoop {
    noting_rounds().hide_progress()
}

/// The loop puts the answers so far before the input of the next round.
fn noting_rounds() -> AgentLoop {
    let three = AgentLoop::new(|_: &LoopRound| true).max_rounds(3);
    three.next_input(|_: &LoopRound| Some("go"))
}

fn agent(client: &FakeClient, set: MiddlewareSet, saves_each_call: bool) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).tools(Weather::new().tool);
    let agent = agent.save_each_call(saves_each_call).middleware(set);
    agent.build().unwrap()
}

/// A tool in the first two rounds.
fn answers() -> [ChatResponse; 5] {
    let again = asks("call_2", "weather_tool", r#"{"location": "Rome"}"#);
    [
        asks_weather("Paris"),
        say("one"),
        again,
        say("two"),
        say("three"),
    ]
}

const ALL: [&str; 10] = [
    "user:text:go",
    "assistant:function_call:call_1",
    "tool:function_result:call_1",
    "assistant:text:one",
    "user:text:go",
    "assistant:function_call:call_2",
    "tool:function_result:call_2",
    "assistant:text:two",
    "user:text:go",
    "assistant:text:three",
];

/// The model reads everything before its answer, one time and in order.
fn check_requests(client: &FakeClient, of: &str) {
    let requests = client.requests();
    for (request, length) in requests.iter().zip([1, 3, 5, 7, 9]) {
        assert_eq!(describe(request.messages.visible()), ALL[..length], "{of}");
    }
}

#[tokio::test]
async fn each_round_reads_the_rounds_before_it() {
    for saves_each_call in [false, true] {
        for is_streamed in [false, true] {
            for has_hooks in [true, false] {
                let set = if has_hooks {
                    hooks(Allow::default())
                } else {
                    MiddlewareSet::new().with_agent(checks_output(Decision::Allow))
                };
                let (session, client) = (Session::new(), FakeClient::new(answers()));
                let agent = agent(&client, set.with_agent(three_rounds()), saves_each_call);
                let run = agent.run("go").session(&session);
                play(run, is_streamed).await.end.unwrap();
                let of = format!("{saves_each_call} {is_streamed} {has_hooks}");
                check_requests(&client, &of);
                assert_eq!(describe(&saved_history(&session)), ALL);

                // The next run is outside of the loop, and it finds everything one time too.
                let agent = ChatAgent::builder(client.clone()).build().unwrap();
                play(agent.run("next").session(&session), false).await;
                let requests = client.requests();
                let last = describe(requests[5].messages.visible());
                assert_eq!(last[..10], ALL);
                assert_eq!(last[10..], ["user:text:next"]);
                assert!(!session.contains(keys::SETTLEMENT), "no results are open");
            }
        }
    }
}

/// The rounds knew each other, and after the no nobody finds a text of them. Only what the tools did stays.
#[tokio::test]
async fn a_no_at_the_end_takes_all_rounds_away() {
    for is_streamed in [false, true] {
        let set = hooks(deny("output", "no")).with_agent(three_rounds());
        let (session, client) = (Session::new(), FakeClient::new(answers()));
        let run = agent(&client, set, false);
        let end = play(run.run("go").session(&session), is_streamed).await;
        assert_eq!(end.reason(), "no");
        check_requests(&client, "a no");
        assert_eq!(describe(&saved_history(&session)), [""; 0]);
        assert_eq!(recorded_results(&session).len(), 2);

        let agent = ChatAgent::builder(client.clone()).build().unwrap();
        play(agent.run("next").session(&session), false).await;
        let requests = client.requests();
        let last = &requests[5].messages;
        assert_eq!(broken_pair(last.visible()), None);
        let last = describe(last.visible());
        for text in ["one", "two", "three"] {
            let refused = format!("assistant:text:{text}");
            assert!(!last.contains(&refused), "{last:?}");
        }
        let text = serde_json::to_string(&session).unwrap();
        for refused in ["\"one\"", "\"two\"", "\"three\""] {
            assert!(!text.contains(refused), "{text}");
        }
    }
}

/// The loop repeats the answers in its notes, and the session keeps the input of a run with a tool. The question of the caller stays,
/// and not the notes.
#[tokio::test]
async fn a_note_with_a_refused_text_does_not_stay() {
    let again = || asks("call_2", "weather_tool", r#"{"location": "Rome"}"#);
    let with_tools = vec![
        asks_weather("Paris"),
        say("private"),
        again(),
        say("private"),
    ];
    let later_tool = vec![say("private"), again(), say("private"), say("private")];
    for (answers, calls) in [(with_tools, 2), (later_tool, 1)] {
        let set = hooks(deny("output", "no")).with_agent(noting_rounds());
        let (session, client) = (Session::new(), FakeClient::new(answers));
        let run = agent(&client, set, false);
        let end = play(run.run("go").session(&session), false).await;
        assert_eq!(end.reason(), "no");
        let requests = client.requests();
        let last = format!("{:?}", requests[requests.len() - 1].messages);
        assert!(last.contains("private"), "the rounds know each other");
        let text = serde_json::to_string(&session).unwrap();
        assert!(!text.contains("private"), "{text}");
        assert_eq!(recorded_results(&session).len(), calls);

        // The caller asks again. The model gets the question one time, with what the tools did.
        let next = FakeClient::default();
        let agent = ChatAgent::builder(next.clone()).build().unwrap();
        play(agent.run("go").session(&session), false).await;
        let requests = next.requests();
        let messages = &requests[0].messages;
        assert_eq!(broken_pair(messages.visible()), None);
        let sent = describe(messages.visible());
        let questions = sent.iter().filter(|one| *one == "user:text:go");
        assert_eq!(questions.count(), 1, "{sent:?}");
        assert_eq!(sent.len(), 1 + 2 * calls, "{sent:?}");
    }
}

/// One run gives two conversations to the agent. Each one knows only its own rounds.
#[tokio::test]
async fn two_sessions_do_not_see_each_other() {
    let (one, two) = (Session::new(), Session::new());
    let other = two.clone();
    let mixes = from_fn(move |context: &mut AgentCall, next| {
        let other = other.clone();
        Box::pin(async move {
            let own = context.request.session.clone();
            for (session, text) in [(Some(other), "b"), (own, "c")] {
                next.run(context).await?;
                context.response().await?;
                context.reply = None;
                context.request.session = session;
                context.request.input = vec![Message::user(text)];
            }
            next.run(context).await
        })
    });
    let client = FakeClient::new([say("1"), say("2"), say("3")]);
    let agent = agent(&client, hooks(Allow::default()).with_agent(mixes), false);
    let run = agent.run("a").session(&one);
    play(run, false).await.end.unwrap();
    let requests = client.requests();
    let request = |place: usize| describe(requests[place].messages.visible());
    assert_eq!(request(1), ["user:text:b"]);
    let expected = ["user:text:a", "assistant:text:1", "user:text:c"];
    assert_eq!(request(2), expected);
    assert_eq!(saved_history(&one).len(), 4);
    assert_eq!(saved_history(&two).len(), 2);
}

/// While the rounds wait, somebody else uses the session. No check allowed the rounds yet, so this run does not see them.
#[tokio::test]
async fn a_run_outside_of_the_loop_sees_no_waiting_round() {
    let (session, outside) = (Session::new(), FakeClient::new([say("x")]));
    let other = ChatAgent::builder(outside.clone()).build().unwrap();
    let copy = session.clone();
    let asks_another = from_fn(move |context: &mut AgentCall, next| {
        let (other, session) = (other.clone(), copy.clone());
        Box::pin(async move {
            next.run(context).await?;
            context.response().await?;
            play(other.run("who?").session(&session), false).await;
            Ok(())
        })
    });
    let client = FakeClient::new([say("private")]);
    let set = hooks(deny("output", "no")).with_agent(asks_another);
    let agent = agent(&client, set, false);
    play(agent.run("go").session(&session), false).await;
    let requests = outside.requests();
    assert_eq!(describe(requests[0].messages.visible()), ["user:text:who?"]);
    let saved = describe(&saved_history(&session));
    assert_eq!(saved, ["user:text:who?", "assistant:text:x"]);
}

/// Each round begins again, so it knows nothing of the rounds that wait.
#[tokio::test]
async fn a_fresh_context_stays_fresh() {
    for saves_each_call in [false, true] {
        let fresh = || three_rounds().fresh_context();
        let (plain, client) = (Session::new(), FakeClient::new(answers()));
        let set = MiddlewareSet::new().with_agent(fresh());
        let without_hooks = agent(&client, set, saves_each_call);
        play(without_hooks.run("go").session(&plain), false).await;

        let (session, client) = (Session::new(), FakeClient::new(answers()));
        let set = hooks(Allow::default()).with_agent(fresh());
        let agent = agent(&client, set, saves_each_call);
        let run = agent.run("go").session(&session);
        play(run, false).await.end.unwrap();
        for (place, calls) in [(0, 0), (2, 0), (4, 0), (1, 1), (3, 1)] {
            let requests = client.requests();
            let request = describe(requests[place].messages.visible());
            let count = |kind: &str| request.iter().filter(|one| one.starts_with(kind)).count();
            assert_eq!(count("assistant:text"), 0, "{place}: {request:?}");
            assert_eq!(count("assistant:function_call"), calls, "{request:?}");
            assert_eq!(count("tool:"), calls, "{place}: {request:?}");
        }
        // After the loop, the session has the last round, with or without hooks.
        let saved = describe(&saved_history(&session));
        assert_eq!(saved, describe(&saved_history(&plain)));
        assert_eq!(saved.last().unwrap(), "assistant:text:three");
        assert!(
            !saved
                .iter()
                .any(|one| one.ends_with(":one") || one.ends_with(":two"))
        );
        assert!(!session.contains(keys::SETTLEMENT));
    }
}
