//! A workflow for callers that nobody knows: one answer counts one time, and each end leaves a clear state.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Error, ErrorKind, Message};
use agent_framework_core::{AgentSetup, StopToken};
use agent_framework_foundry_hosting::{
    FoundryServer, HostConfig, StoreErrorKind, WorkflowSource, WorkflowTurn,
};
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsWorkflowHost};
use agent_framework_testkit::{
    Act, ActingAgent, FakeClient, Logs, Reply, in_time, say, text_updates, update,
};
use agent_framework_workflows::{AgentExecutor, Context, Executor, Workflow, WorkflowBuilder};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::support::flows::{Notes, decide_all, flow, host, reviews, text_turn, ticket_turn};
use crate::support::states::States;
use crate::support::{Caller, Reader, local, until};

const FAILED: &str = "Workflow invocation failed.";

fn text(is_stream: bool) -> Value {
    json!({"text": "my secret", "stream": is_stream})
}

/// The questions of a review are open. Gives them, and a function for a new container.
async fn asked(states: &States, replies: &Notes) -> (Vec<Value>, impl Fn(&str) -> Caller) {
    let (states, replies) = (states.clone(), replies.clone());
    let container = move |call: &str| {
        let replies = replies.clone();
        let make = move || reviews(&Notes::default(), &replies);
        Caller::hosted(host(&states, make, ticket_turn)).as_user("user-1", call)
    };
    let ticket = json!({"ticket_id": "T-1", "stream": false});
    let questions = container("call-1").send(&ticket).await.questions();
    assert_eq!(questions.len(), 2);
    (questions, container)
}

/// Two containers get the same answer at the same time.
#[tokio::test]
async fn an_answer_counts_one_time_in_all_containers() {
    let (states, replies) = (States::default(), Notes::default());
    let (questions, container) = asked(&states, &replies).await;
    let yes = decide_all(&questions, true, false);
    let (one, two) = (container("call-2"), container("call-3"));
    let (one, two) = tokio::join!(one.send(&yes), two.send(&yes));
    let worked = [&one, &two];
    let worked = worked.iter().filter(|reply| reply.status == 200).count();
    assert_eq!((worked, replies.all().len()), (1, 2));
    let lost = if one.status == 200 { two } else { one };
    assert_eq!(lost.status, 409);
    // The questions are closed, so another decision changes nothing.
    let no = decide_all(&questions, false, false);
    assert_ne!(container("call-4").send(&no).await.status, 200);
    assert_eq!(replies.all().len(), 2);
}

/// The container dies while it works on the answer. Nobody knows what it did, so nobody may do it again.
#[tokio::test]
async fn a_crash_in_the_middle_never_repeats_an_answer() {
    let (states, replies) = (States::default(), Notes::default());
    let (questions, container) = asked(&states, &replies).await;
    // The first container takes the conversation, and writes nothing after it.
    let writes = AtomicUsize::new(0);
    states.fail_put(move |_, _| {
        let is_dead = writes.fetch_add(1, Ordering::SeqCst) >= 2;
        is_dead.then_some(StoreErrorKind::Unavailable)
    });
    let yes = decide_all(&questions, true, false);
    let died = container("call-2").send(&yes).await;
    assert_ne!(died.status, 200);
    assert!(!died.body.contains("secret"));
    let done = replies.all().len();
    states.repair();
    for call in ["call-2", "call-3"] {
        let reply = container(call).send(&yes).await;
        assert_eq!(reply.status, 409, "{reply:?}");
        assert_eq!(replies.all().len(), done);
    }
}

/// The ids of the questions are no secret. Only the person who got them can answer.
#[tokio::test]
async fn nobody_answers_the_question_of_another_person() {
    let (states, replies) = (States::default(), Notes::default());
    let (questions, container) = asked(&states, &replies).await;
    let yes = decide_all(&questions, true, false);
    let mut claims = yes.clone();
    claims["user_id"] = json!("user-1");
    claims["session_id"] = json!("session");
    let other = container("call-2").as_user("user-2", "call-2");
    for body in [&yes, &claims] {
        assert_eq!(other.send(body).await.status, 409);
    }
    let elsewhere = container("call-2").with_session("other");
    assert_eq!(elsewhere.send(&yes).await.status, 409);
    assert_eq!(replies.all().len(), 0);
    assert_eq!(container("call-2").send(&yes).await.status, 200);
}

fn breaks(make: fn() -> Workflow) -> (States, Caller) {
    let states = States::default();
    let caller = Caller::local(host(&states, make, text_turn));
    (states, caller)
}

#[tokio::test]
async fn a_panic_is_a_failure_that_shows_nothing() {
    let logs = Logs::start();
    for is_stream in [false, true] {
        let (states, caller) = breaks(|| {
            let run = |text: String, _: Context| async move { panic!("a bad word in {text}") };
            flow("panics", &Executor::function("start", run).unwrap())
        });
        let call = caller.with_header("x-agent-foundry-call-id", "call-1");
        let reply = call.send(&text(is_stream)).await;
        assert_eq!(reply.assert_only(500, "workflow_invocation_failed"), FAILED);
        assert!(!reply.body.contains("secret"));
        // The state is closed, and the session is not busy.
        assert_eq!(states.status("call-1").await.as_deref(), Some("blocked"));
        assert_eq!(caller.send(&text(is_stream)).await.failure().0, 409);
    }
    let texts = logs.texts().join("\n");
    assert!(!texts.contains("secret"), "{texts}");
}

/// An error of an executor and an error of a store can have words of a person.
#[tokio::test]
async fn the_log_has_nothing_of_a_person() {
    let logs = Logs::start();
    let (states, caller) = breaks(|| {
        let run = |text: String, _: Context| async move {
            Err::<(), _>(Error::new(ErrorKind::Integration, text).into())
        };
        flow("fails", &Executor::function("start", run).unwrap())
    });
    let caller = caller.as_user("secret-user", "secret-call");
    caller
        .send(&text(false))
        .await
        .assert_only(500, "workflow_invocation_failed");
    states.fail_put(|_, _| Some(StoreErrorKind::Unavailable));
    let other = caller.with_session("secret-session");
    let reply = other.send(&text(true)).await;
    assert_eq!(reply.failure().0, 500);
    let texts = logs.texts();
    assert_ne!(texts, [] as [String; 0]);
    assert!(
        texts.iter().all(|line| !line.contains("secret")),
        "{texts:?}"
    );
}

/// The service stops the container in the middle of a turn. The turn ends in order before the process does.
#[tokio::test]
async fn the_end_of_the_server_closes_an_open_turn() {
    let (states, started) = (States::default(), Notes::default());
    let own = started.clone();
    let make = move || {
        let started = own.clone();
        let run = move |_: String, ctx: Context<(), String>| {
            let started = started.clone();
            async move {
                ctx.output("partial".to_owned());
                started.add("start");
                std::future::pending::<()>().await;
                Ok(())
            }
        };
        flow("waits", &Executor::function("start", run).unwrap())
    };
    let config = HostConfig {
        shutdown_timeout: Duration::from_millis(500),
        ..local()
    };
    let server = FoundryServer::from(config).with(host(&states, make, text_turn));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let stop = StopToken::new();
    let serving = {
        let (stop, server) = (stop.clone(), server.unwrap());
        tokio::spawn(async move { server.serve(listener, &stop).await })
    };
    let body = text(true).to_string();
    let head = "POST /invocations?agent_session_id=session HTTP/1.1\r\nhost: test\r\n";
    let call = "x-agent-foundry-call-id: call-1\r\n";
    let request = format!("{head}{call}content-length: {}\r\n\r\n{body}", body.len());
    let mut caller = tokio::net::TcpStream::connect(address).await.unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut caller, request.as_bytes())
        .await
        .unwrap();
    until(|| started.all().len() == 1).await;
    stop.stop("the container ends");
    in_time(serving).await.unwrap().unwrap();
    // Nobody can go on with half of a turn.
    assert_eq!(states.status("call-1").await.as_deref(), Some("blocked"));
}

/// A caller that reads nothing holds the workflow, and its frames do not fill the memory.
#[tokio::test]
async fn a_slow_reader_stops_the_workflow() {
    let word = text_updates("msg-1", &["word "]).remove(0);
    let agent = ActingAgent::new(Act::Endless(Box::new(word))).with_setup(AgentSetup::default());
    let own = agent.clone();
    let make = move || {
        let talk = Executor::function("start", |text: String, ctx: Context<String>| async move {
            ctx.send(text);
            Ok(())
        });
        let (talk, agent) = (talk.unwrap(), AgentExecutor::new(Arc::new(own.clone())));
        let agent = agent.id("talker").build().unwrap();
        let flow = WorkflowBuilder::new(&talk).name("endless");
        flow.edge(&talk, &agent).build().unwrap()
    };
    let caller = Caller::local(host(&States::default(), make, text_turn));
    let mut reader = Reader::new(caller.open(&text(true)).await);
    reader.next().await.unwrap();
    until(|| agent.sent() > 10).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let sent = agent.sent();
    assert!(sent < 200, "{sent}");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(agent.sent(), sent);
    drop(reader);
    until(|| agent.open_runs() == 0).await;
}

/// A workflow whose only executor is an agent with a tool `pay`.
fn with_model(
    states: &States,
    client: &FakeClient,
    pay: impl Fn(()) + Send + Sync + 'static,
) -> InvocationsWorkflowHost {
    let (client, pay) = (client.clone(), Arc::new(pay));
    let source = WorkflowSource::new(move |_: Arc<InvocationRequest>| {
        let pay = Arc::clone(&pay);
        let tool = agent_framework_testkit::tool("pay", &[], move |_| {
            pay(());
            "paid".to_owned()
        });
        let agent = ChatAgent::builder(client.clone())
            .name("payer")
            .tools([tool]);
        let agent = agent.build();
        async move {
            let agent = AgentExecutor::new(Arc::new(agent?)).id("payer").build()?;
            WorkflowBuilder::new(&agent).name("payer").build()
        }
    });
    let parse = |request: Arc<InvocationRequest>| async move {
        let body: Value = request.json()?;
        let turn = WorkflowTurn::input(vec![Message::user("pay")]);
        Ok(turn.with_stream(body["stream"] == true))
    };
    InvocationsWorkflowHost::new(source, parse).state(Arc::new(states.clone()))
}

/// The call is complete, but the model never says that its answer is.
#[tokio::test]
async fn a_call_of_a_broken_answer_never_runs() {
    let call = || vec![update(vec![Content::function_call("call-1", "pay", "{}")])];
    let broken = Error::new(ErrorKind::ChatClient, "the connection broke");
    let ran = Arc::new(AtomicUsize::new(0));
    let model = FakeClient::new([Reply::Broken(call(), broken), say("Hello.").into()]);
    let count = Arc::clone(&ran);
    let host = with_model(&States::default(), &model, move |()| {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let caller = Caller::local(host);
    let reply = caller.send(&text(true)).await;
    assert_eq!(reply.failure().2, FAILED);
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

/// Two answers of one session at the same time, in one container.
#[tokio::test]
async fn a_busy_session_refuses_and_changes_nothing() {
    let (states, gate) = (States::default(), Arc::new(Semaphore::new(0)));
    let started = Notes::default();
    let make = {
        let (gate, started) = (Arc::clone(&gate), started.clone());
        move || {
            let (gate, started) = (Arc::clone(&gate), started.clone());
            let run = move |text: String, ctx: Context<(), String>| {
                let gate = Arc::clone(&gate);
                started.add("start");
                async move {
                    gate.acquire().await?.forget();
                    ctx.output(text);
                    Ok(())
                }
            };
            flow("waits", &Executor::function("start", run).unwrap())
        }
    };
    let caller = Caller::local(host(&states, make, text_turn));
    let first = {
        let caller = caller.clone();
        tokio::spawn(async move { caller.send(&text(false)).await })
    };
    until(|| started.all().len() == 1).await;
    let before = states.seen().len();
    caller.send(&text(true)).await.assert_locked();
    assert_eq!(states.seen().len(), before);
    gate.add_permits(1);
    assert_eq!(in_time(first).await.unwrap().outputs(), ["my secret"]);
}
