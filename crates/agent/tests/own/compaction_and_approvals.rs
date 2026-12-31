//! A question for a person waits, the conversation gets smaller, and the program starts again.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_compaction::{
    SlidingWindowStrategy, ToolResultCompactionStrategy, TruncationStrategy, from_groups,
};
use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, FunctionCall, Message, Role,
};
use agent_framework_core::{AgentExt, Compaction, CompactionStrategy, History, Session};
use agent_framework_testkit::{
    FakeClient, Reply, answer, broken_pair, in_time, reloaded, results, say, tool,
};
use serde_json::json;

type Paid = Arc<Mutex<Vec<String>>>;

/// An agent as after a start of the program. Only the session and the service remember something.
fn agent(client: &FakeClient, paid: &Paid, rule: usize, saves_each_call: bool) -> ChatAgent {
    let paid = Arc::clone(paid);
    let pay = tool("pay", &["to"], move |arguments| {
        let to = arguments["to"].as_str().unwrap().to_owned();
        paid.lock().unwrap().push(to.clone());
        format!("paid {to}")
    });
    let agent = ChatAgent::builder(client.clone()).tools(pay.needs_approval());
    let agent = agent.compaction(rules().swap_remove(rule));
    let history = SessionHistory::new().skip_excluded();
    let agent = agent.provider(History::new(history));
    agent.save_each_call(saves_each_call).build().unwrap()
}

/// Rules that leave as little as they can.
fn rules() -> Vec<Compaction> {
    let hide_all = from_groups("hide all but the last", |groups| {
        let all: Vec<_> = groups.visible().map(|group| group.index()).collect();
        for index in all.split_last().map_or(&[][..], |(_, old)| old) {
            groups.exclude(*index, "test");
        }
    });
    let sum_up = from_groups("one summary", |groups| {
        let all: Vec<_> = groups.visible().map(|group| group.index()).collect();
        if let Some((_, old)) = all.split_last().filter(|(_, old)| old.len() > 1) {
            groups.summarize(old, "summary", "a summary", "test");
        }
    });
    vec![
        Compaction::default(),
        of(SlidingWindowStrategy::new(1).unwrap()),
        of(ToolResultCompactionStrategy::new(0)),
        of(TruncationStrategy::new(1, 1).unwrap()),
        of(hide_all),
        of(sum_up),
    ]
}

fn of(rule: impl CompactionStrategy + 'static) -> Compaction {
    Compaction::new(rule)
}

fn pay(call_id: &str, to: &str) -> Content {
    FunctionCall::new(call_id, "pay", json!({"to": to}).to_string()).into()
}

/// The answers of the person: yes to the calls with these ids, and no to the others.
fn decide(paused: &AgentResponse, yes: &[&str]) -> Vec<Content> {
    let requests = paused.user_input_requests();
    let answers = requests.map(|request| {
        let call = &request.as_approval_request().unwrap().function_call;
        let call_id = &call.as_function_call().unwrap().call_id;
        request.to_approval_response(yes.contains(&call_id.as_str()))
    });
    answers.collect::<Result<_, _>>().unwrap()
}

async fn ask(agent: &ChatAgent, session: &Session, input: Vec<Content>) -> AgentResponse {
    let input = Message::new(Role::USER, input);
    in_time(agent.run(input).session(session)).await.unwrap()
}

/// Has three turns, and then waits with two payments.
async fn paused(agent: &ChatAgent, session: &Session) -> AgentResponse {
    for text in ["one", "two", "three"] {
        ask(agent, session, vec![text.into()]).await;
    }
    let paused = ask(agent, session, vec!["pay both".into()]).await;
    assert_eq!(paused.user_input_requests().count(), 2);
    paused
}

fn replies() -> Vec<Reply> {
    let texts = ["1", "2", "3"].map(|text| say(text).into());
    let both = answer(vec![pay("c1", "anna"), pay("c2", "ben")]);
    let more = [both, say("done"), say("fine"), say("bye")];
    let more = more.map(Reply::from);
    texts.into_iter().chain(more).collect()
}

fn check_requests(client: &FakeClient) {
    for request in client.requests() {
        assert_eq!(broken_pair(request.messages.visible()), None);
    }
}

/// All rules, with a save at the end and with one after each call.
fn cases() -> impl Iterator<Item = (usize, bool)> {
    (0..rules().len()).flat_map(|rule| [(rule, false), (rule, true)])
}

#[tokio::test]
async fn an_open_approval_outlives_a_compaction_and_a_restart() {
    for (rule, each_call) in cases() {
        let (client, paid) = (FakeClient::new(replies()), Paid::default());
        let start = || agent(&client, &paid, rule, each_call);
        let session = Session::new();
        let asked = paused(&start(), &session).await;
        let session = reloaded(&session);

        let decisions = decide(&asked, &["c1"]);
        let done = ask(&start(), &session, decisions.clone()).await;
        assert_eq!(done.text(), "done", "{rule} {each_call}");
        assert_eq!(*paid.lock().unwrap(), ["anna"], "{rule} {each_call}");
        // The model must know what happened to each call, also when all older messages are away.
        let last = client.requests().pop().unwrap();
        let last: Vec<Message> = last.messages.visible().cloned().collect();
        let texts = last.iter().map(Message::text);
        let known = results(&last).into_iter().map(|(_, text)| text.to_string());
        // One of the rules puts the results into a text.
        let known = texts.chain(known).collect::<Vec<_>>().join("\n");
        assert!(known.contains("paid anna"), "{rule} {each_call} {known}");
        assert!(!known.contains("paid ben"), "{rule} {each_call} {known}");

        // The decisions are used up, also after one more start.
        let session = reloaded(&session);
        let _ = in_time(
            start()
                .run(Message::new(Role::USER, decisions))
                .session(&session),
        )
        .await;
        ask(&start(), &session, vec!["thanks".into()]).await;
        assert_eq!(*paid.lock().unwrap(), ["anna"], "{rule} {each_call}");
        check_requests(&client);
    }
}

/// A yes with the id of one call and the arguments of another one, or with arguments that nobody saw.
#[tokio::test]
async fn a_yes_fits_only_its_own_call_after_a_compaction_and_a_restart() {
    for (rule, each_call) in cases() {
        for (call_id, to) in [("c1", "mallory"), ("c1", "ben"), ("c9", "anna")] {
            let (client, paid) = (FakeClient::new(replies()), Paid::default());
            let session = Session::new();
            let asked = paused(&agent(&client, &paid, rule, each_call), &session).await;
            let session = reloaded(&session);
            let mut decisions = decide(&asked, &["c1"]);
            let ContentKind::ApprovalResponse(yes) = &mut decisions[0].kind else {
                panic!("{:?}", decisions[0]);
            };
            yes.function_call = Some(Box::new(pay(call_id, to)));
            let agent = agent(&client, &paid, rule, each_call);
            let run = agent
                .run(Message::new(Role::USER, decisions))
                .session(&session);
            let _ = in_time(run).await;
            let paid = paid.lock().unwrap().clone();
            assert_eq!(paid, [""; 0], "{rule} {each_call} {call_id} {to}");
            check_requests(&client);
        }
    }
}

/// The person writes something else first. The question still waits, and the model sees no call without a result.
#[tokio::test]
async fn another_message_before_the_decision_starts_no_call() {
    for (rule, each_call) in cases() {
        let (client, paid) = (FakeClient::new(replies()), Paid::default());
        let start = || agent(&client, &paid, rule, each_call);
        let session = Session::new();
        let asked = paused(&start(), &session).await;
        let session = reloaded(&session);
        ask(&start(), &session, vec!["wait".into()]).await;
        assert_eq!(*paid.lock().unwrap(), [""; 0]);
        let session = reloaded(&session);
        ask(&start(), &session, vec!["and now?".into()]).await;
        assert_eq!(*paid.lock().unwrap(), [""; 0]);
        let decisions = Message::new(Role::USER, decide(&asked, &["c1"]));
        let late = start();
        let run = late.run(decisions).session(&session);
        in_time(run).await.unwrap();
        assert_eq!(*paid.lock().unwrap(), ["anna"], "{rule} {each_call}");
        check_requests(&client);
    }
}
