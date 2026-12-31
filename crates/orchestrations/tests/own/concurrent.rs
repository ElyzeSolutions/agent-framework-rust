//! Agents at the same time: failure, stop, restart and order.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message};
use agent_framework_orchestrations::{AgentRequestInfoResponse, ConcurrentBuilder};
use agent_framework_testkit::{AgentReply, ScriptedAgent, in_time};
use agent_framework_workflows::{
    AgentExecutorResponse, CheckpointStorage as _, InMemoryCheckpointStorage, RunState, Workflow,
};
use futures_util::StreamExt as _;

use crate::common::{done, echo, outputs, pairs, streamed};
use crate::helpers::all_run;

fn texts(answer: &AgentResponse) -> Vec<String> {
    answer.messages.iter().map(Message::text).collect()
}

/// The run ends with the error of the agent, and the others stop. The same builder makes a new workflow without old answers.
#[tokio::test]
async fn one_agent_that_fails_ends_the_run() {
    let good = echo("good");
    let bad = ScriptedAgent::new("bad", |run, _| match run {
        1 => AgentReply::Broken(Error::new(ErrorKind::ChatClient, "no service")),
        _ => "bad is back".into(),
    });
    let slow = ScriptedAgent::new("slow", |_, request| {
        let is_first = request.input[0].text() == "one";
        if is_first {
            AgentReply::Silent
        } else {
            "slow reply".into()
        }
    });
    let builder = ConcurrentBuilder::new([&good, &bad, &slow]);
    let workflow = builder.build().unwrap();
    let error = in_time(workflow.run("one".to_owned())).await.unwrap_err();
    assert!(error.to_string().contains("no service"), "{error}");
    assert_eq!(slow.open_runs(), 0);

    let result = done(builder.build().unwrap().run("two".to_owned())).await;
    let answers = result.outputs::<AgentResponse>();
    assert_eq!(answers.len(), 1);
    let expected = ["good reply", "bad is back", "slow reply"];
    assert_eq!(texts(&answers[0]), expected);
}

/// A run that failed goes on from its last checkpoint. The agents of the failed round all run again.
#[tokio::test]
async fn a_failed_run_goes_on_from_a_checkpoint() {
    let good = echo("good");
    let bad = ScriptedAgent::new("bad", |run, _| match run {
        1 => AgentReply::Broken(Error::new(ErrorKind::ChatClient, "no service")),
        _ => "bad is back".into(),
    });
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let shared: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
    let builder = ConcurrentBuilder::new([&good, &bad]).checkpoints(shared);
    let workflow = builder.build().unwrap();
    in_time(workflow.run("one".to_owned())).await.unwrap_err();
    let saved = storage.latest("Concurrent").await.unwrap().unwrap();
    let result = done(workflow.resume().checkpoint(saved.checkpoint_id)).await;
    let answers = result.outputs::<AgentResponse>();
    assert_eq!(texts(&answers[0]), ["good reply", "bad is back"]);
    assert_eq!(bad.inputs(), [["one"], ["one"]]);
}

/// The failure says which agent it was.
#[tokio::test]
async fn a_failure_names_its_agent() {
    let bad = Error::new(ErrorKind::ChatClient, "no service");
    let agents = [echo("good"), ScriptedAgent::saying("bad", bad)];
    let workflow = ConcurrentBuilder::new(agents).build().unwrap();
    let mut stream = workflow.run("one".to_owned()).stream();
    let mut failed = Vec::new();
    while let Some(Ok(event)) = in_time(stream.next()).await {
        if event.name() == "executor_failed" {
            failed.extend(event.executor_id().map(str::to_owned));
        }
    }
    assert_eq!(failed, ["bad"]);
}

/// A stop and a reader that goes away both end all agents.
#[tokio::test]
async fn a_stop_reaches_all_agents() {
    let silent = |name| ScriptedAgent::saying(name, AgentReply::Silent);
    let (one, two) = (silent("one"), silent("two"));
    let workflow = ConcurrentBuilder::new([&one, &two]).build().unwrap();
    let token = StopToken::new();
    let run = workflow.run("go".to_owned()).stop(&token);
    let run = tokio::spawn(run.into_future());
    all_run(&[&one, &two]).await;
    token.stop("enough");
    let end = in_time(run).await.unwrap();
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!((one.open_runs(), two.open_runs()), (0, 0));
    assert_eq!(workflow.status(), RunState::Cancelled);

    let mut stream = workflow.run("again".to_owned()).stream();
    let reader = tokio::spawn(async move { while stream.next().await.is_some() {} });
    all_run(&[&one, &two]).await;
    reader.abort();
    let gone = async {
        while one.open_runs() + two.open_runs() > 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    in_time(gone).await;
}

/// The person approves one answer, the program restarts, and then the person asks the other agent for more.
#[tokio::test]
async fn an_approval_goes_on_in_another_process() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let agents = || [echo("one"), echo("two")];
    let build = |agents: &[Arc<ScriptedAgent>]| -> Workflow {
        let storage: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
        let builder = ConcurrentBuilder::new(agents).checkpoints(storage);
        builder.with_request_info().build().unwrap()
    };
    let first = build(&agents());
    let result = done(first.run("hello".to_owned())).await;
    let id_of = |name: &str| {
        let requests = result.requests().into_iter();
        let mut requests = requests.filter(|request| {
            let answer: AgentExecutorResponse = request.data.get().unwrap();
            answer.executor_id == name
        });
        requests.next().unwrap().request_id.clone()
    };
    let good = AgentRequestInfoResponse::approve();
    let half = done(first.resume().answer(id_of("one"), good.clone())).await;
    assert_eq!(half.output_values().len(), 0);

    let agents = agents();
    let second = build(&agents);
    let saved = storage.latest("Concurrent").await.unwrap().unwrap();
    let more = AgentRequestInfoResponse::from_messages(["more, please"]);
    let run = second.resume().checkpoint(saved.checkpoint_id);
    let asked = done(run.answer(id_of("two"), more)).await;
    assert_eq!(asked.output_values().len(), 0);
    assert_eq!(agents[0].runs(), 0);
    assert_eq!(agents[1].inputs(), [["more, please"]]);

    let id = asked.requests()[0].request_id.as_str();
    let end = done(second.resume().answer(id, good)).await;
    let answers = end.outputs::<AgentResponse>();
    assert_eq!(texts(&answers[0]), ["one reply", "two reply"]);
}

/// The answers have the order of the participants, whoever is the first.
#[tokio::test]
async fn the_answers_keep_the_order_of_the_participants() {
    let names = ["d", "a", "c", "b"];
    let workflow = ConcurrentBuilder::new(names.map(echo)).build().unwrap();
    let result = done(workflow.run("hello".to_owned())).await;
    let answer = &result.outputs::<AgentResponse>()[0];
    let authors: Vec<_> = answer.messages.iter().collect();
    let authors: Vec<_> = authors
        .iter()
        .map(|one| one.author_name.as_deref())
        .collect();
    assert_eq!(authors, names.map(Some));
}

/// Nobody sees what another agent says.
#[tokio::test]
async fn each_agent_gets_only_the_question() {
    let agents = [echo("one"), echo("two")];
    let workflow = ConcurrentBuilder::new(&agents).build().unwrap();
    done(workflow.run("first".to_owned())).await;
    done(workflow.run("second".to_owned())).await;
    for agent in &agents {
        assert_eq!(agent.inputs(), [["first"], ["second"]]);
    }
}

/// One agent alone is a team, too, and a stream says who speaks.
#[tokio::test]
async fn one_agent_alone_works() {
    let builder = ConcurrentBuilder::new([echo("only")]).output_from_all();
    let events = streamed(builder.build().unwrap().run("hello".to_owned())).await;
    let expected = [("only", "only reply"), ("aggregator", "only reply")];
    assert_eq!(outputs(&events), pairs(&expected));
}

/// An error of the function that joins the answers is the error of the run.
#[tokio::test]
async fn an_aggregator_can_fail() {
    let fail = |_| async { Err::<String, _>("cannot join".into()) };
    let builder = ConcurrentBuilder::new([echo("one"), echo("two")]);
    let workflow = builder.aggregate("join", fail).build().unwrap();
    let error = in_time(workflow.run("hello".to_owned())).await.unwrap_err();
    assert!(error.to_string().contains("cannot join"), "{error}");
}

/// The input can have old answers. They are not the answer of a participant that says nothing.
#[tokio::test]
async fn an_old_answer_does_not_speak_for_a_silent_participant() {
    let empty = ScriptedAgent::saying("empty", AgentResponse::default());
    let fresh = ScriptedAgent::saying("fresh", "new");
    let workflow = ConcurrentBuilder::new([empty, fresh]).build().unwrap();
    let input = vec![Message::assistant("old"), Message::user("continue")];
    let result = done(workflow.run(input)).await;
    let answers = result.outputs::<AgentResponse>();
    assert_eq!(texts(&answers[0]), ["new"]);
}
