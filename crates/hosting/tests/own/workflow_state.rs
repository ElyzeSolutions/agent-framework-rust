//! Workflows of several people.

use std::sync::{Arc, Mutex};

use agent_framework_core::StopToken;
use agent_framework_core::types::Result;
use agent_framework_hosting::{Owner, WorkflowState};
use agent_framework_testkit::{Act, ActingAgent, in_time};
use agent_framework_workflows::{
    CheckpointStorage, Executor, InMemoryCheckpointStorage, SubWorkflow, Workflow, WorkflowBuilder,
    WorkflowEvent,
};
use futures_util::StreamExt as _;

use crate::workflows::{
    approval_gate, counting, failing, key, messages, say, texts, turn, with_agent,
};

fn failing_state() -> WorkflowState {
    WorkflowState::new("flow", async || failing())
}

/// Starts a turn and leaves after its first round.
async fn leave_early(state: &WorkflowState, text: &str) {
    let key = key(state, "s1");
    let turn = state.open(&key, &StopToken::new()).await.unwrap();
    let mut events = Box::pin(turn.stream(|workflow| workflow.run(text.to_owned())));
    while let Some(event) = in_time(events.next()).await {
        if matches!(event.unwrap(), WorkflowEvent::SuperstepCompleted { .. }) {
            return;
        }
    }
}

#[tokio::test]
async fn two_people_with_the_same_id_have_two_conversations() {
    let places = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&places);
    let storages = [(); 2].map(|()| Arc::new(InMemoryCheckpointStorage::default()));
    let state = WorkflowState::new("flow", async || counting()).checkpoints(move |id| {
        let mut seen = seen.lock().unwrap();
        let place = seen.iter().position(|one| one == id).unwrap_or_else(|| {
            seen.push(id.to_owned());
            seen.len() - 1
        });
        Arc::<InMemoryCheckpointStorage>::clone(&storages[place])
    });

    for (person, expected) in [("ana", 1), ("ben", 1), ("ana", 2)] {
        let key = state.key(&Owner::new(person).unwrap(), "s1").unwrap();
        let turn = state.open(&key, &StopToken::new()).await.unwrap();
        let result = turn.run(|workflow| workflow.run("go".to_owned())).await;
        assert_eq!(texts(&result.unwrap()), [format!("count:{expected}")]);
    }
    assert!(!places.lock().unwrap().iter().any(|id| id.contains("ana")));
}

#[tokio::test]
async fn an_agent_in_a_workflow_keeps_its_history() {
    let agent = ActingAgent::new(Act::say("ok"));
    let shared = agent.clone();
    let make = move || std::future::ready(with_agent(shared.clone()));
    let state = WorkflowState::new("flow", make);
    for id in ["s1", "s1", "s2"] {
        say(&state, id, messages("Hi")).await.unwrap();
    }
    let requests = agent.requests().into_iter();
    let runs = requests.map(|request| request.session.unwrap().get::<u64>("runs"));
    let runs: Vec<_> = runs.map(|runs| runs.unwrap().unwrap()).collect();
    assert_eq!(runs, [1, 2, 1]);
}

#[tokio::test]
async fn a_failed_turn_changes_nothing() {
    let state = failing_state();
    say(&state, "s1", "good".to_owned()).await.unwrap();
    say(&state, "s1", "bad".to_owned()).await.unwrap_err();
    let result = say(&state, "s1", "good".to_owned()).await.unwrap();
    assert_eq!(texts(&result), ["good:2"]);
}

#[tokio::test]
async fn a_failed_stream_ends_with_the_error_and_changes_nothing() {
    let state = failing_state();
    let key = key(&state, "s1");
    let turn = state.open(&key, &StopToken::new()).await.unwrap();
    let events = turn.stream(|workflow| workflow.run("bad".to_owned()));
    let events: Vec<_> = in_time(events.collect()).await;
    assert!(events.last().unwrap().is_err());
    assert_eq!(events.iter().filter(|event| event.is_err()).count(), 1);

    let result = say(&state, "s1", "good".to_owned()).await.unwrap();
    assert_eq!(texts(&result), ["good:1"]);
}

#[tokio::test]
async fn the_next_turn_finishes_a_stopped_one() {
    let state = failing_state();
    leave_early(&state, "first").await;

    let key = key(&state, "s1");
    let turn = in_time(state.open(&key, &StopToken::new())).await.unwrap();
    assert_eq!(texts(turn.earlier().unwrap()), ["first:1"]);
    let result = turn.run(|workflow| workflow.run("second".to_owned()));
    assert_eq!(texts(&result.await.unwrap()), ["second:2"]);
}

/// Else nobody could use this conversation again.
#[tokio::test]
async fn a_stopped_turn_whose_rest_fails_is_left_out() {
    let state = failing_state();
    say(&state, "s1", "good".to_owned()).await.unwrap();
    leave_early(&state, "bad").await;

    let key = key(&state, "s1");
    let turn = in_time(state.open(&key, &StopToken::new())).await.unwrap();
    assert!(turn.earlier().is_none());
    let result = turn.run(|workflow| workflow.run("good".to_owned()));
    assert_eq!(texts(&result.await.unwrap()), ["good:2"]);
}

#[tokio::test]
async fn an_answer_counts_one_time_and_only_in_its_conversation() {
    let state = WorkflowState::new("flow", async || approval_gate());
    let asked = say(&state, "s1", "deploy".to_owned()).await.unwrap();
    let id = asked.requests()[0].request_id.clone();
    let answer = async |session: &str| {
        let answer = "yes".to_owned();
        turn(&state, session, |flow| {
            flow.resume().answer(id.clone(), answer)
        })
        .await
    };

    answer("s2").await.unwrap_err();
    assert_eq!(texts(&answer("s1").await.unwrap()), ["approved:yes"]);
    answer("s1").await.unwrap_err();
}

#[tokio::test]
async fn turns_in_one_conversation_wait_for_each_other() {
    let state = WorkflowState::new("flow", async || counting());
    let turns = (0..5).map(|_| say(&state, "s1", "go".to_owned()));
    let results = futures_util::future::join_all(turns).await;
    let mut counts: Vec<_> = results
        .iter()
        .flat_map(|one| texts(one.as_ref().unwrap()))
        .collect();
    counts.sort_unstable();
    assert_eq!(
        counts,
        ["count:1", "count:2", "count:3", "count:4", "count:5"]
    );
}

#[tokio::test]
async fn a_turn_that_waits_can_be_stopped() {
    let state = WorkflowState::new("flow", async || counting());
    let key = key(&state, "s1");
    let _first = state.open(&key, &StopToken::new()).await.unwrap();
    let stop = StopToken::new();
    let (second, ()) =
        in_time(async { tokio::join!(state.open(&key, &stop), async { stop.stop("enough") }) })
            .await;
    assert!(second.is_err());
}

#[tokio::test]
async fn a_long_conversation_keeps_few_checkpoints_and_can_be_deleted() {
    let storage = Arc::new(InMemoryCheckpointStorage::default());
    let shared = Arc::clone(&storage);
    let state = WorkflowState::new("flow", async || counting());
    let state = state.checkpoints(move |_| Arc::<InMemoryCheckpointStorage>::clone(&shared));
    for _ in 0..10 {
        say(&state, "s1", "go".to_owned()).await.unwrap();
    }
    let count = storage.list("counting").await.unwrap().len();
    assert!((1..=4).contains(&count), "{count}");

    state.delete(&key(&state, "s1")).await.unwrap();
    assert!(storage.list("counting").await.unwrap().is_empty());
    let result = say(&state, "s1", "go".to_owned()).await.unwrap();
    assert_eq!(texts(&result), ["count:1"]);
}

#[tokio::test]
async fn a_workflow_without_a_name_is_refused() {
    let state = WorkflowState::new("flow", async || -> Result<Workflow> {
        let echo = Executor::function(
            "echo",
            |_: String, _: agent_framework_workflows::Context| async { Ok(()) },
        )?;
        WorkflowBuilder::new(&echo).build()
    });
    let error = state.workflow().await.unwrap_err();
    assert!(error.to_string().contains("needs a name"), "{error}");
}

#[tokio::test]
async fn an_executor_inside_of_another_workflow_cannot_come_again() {
    let inner = counting().unwrap();
    let state = WorkflowState::new("flow", move || {
        let build = || -> Result<Workflow> {
            let nested = SubWorkflow::new("inner", &inner).build()?;
            WorkflowBuilder::new(&nested).name("outer").build()
        };
        std::future::ready(build())
    });
    let error = state.workflow().await.unwrap_err();
    assert!(error.to_string().contains("share its state"), "{error}");
}

#[tokio::test]
async fn many_conversations_of_one_person_keep_the_one_of_another() {
    let state = WorkflowState::new("flow", async || counting());
    let ben = state.key(&Owner::new("ben").unwrap(), "s1").unwrap();
    let ask = async || {
        let turn = state.open(&ben, &StopToken::new()).await.unwrap();
        let result = turn.run(|workflow| workflow.run("go".to_owned())).await;
        texts(&result.unwrap())
    };
    assert_eq!(ask().await, ["count:1"]);
    let ana = Owner::new("ana").unwrap();
    for number in 0..1000 {
        let key = state.key(&ana, &number.to_string()).unwrap();
        drop(state.open(&key, &StopToken::new()).await.unwrap());
    }
    assert_eq!(ask().await, ["count:2"]);
}

/// Opens a turn and drops it at once.
async fn visit(state: &WorkflowState, id: &str) {
    let key = key(state, id);
    drop(state.open(&key, &StopToken::new()).await.unwrap());
}

async fn count(state: &WorkflowState, id: &str) -> Vec<String> {
    texts(&say(state, id, "go".to_owned()).await.unwrap())
}

/// The end of the turn is a use too. Else the conversation with the longest turn is the next one to go.
#[tokio::test]
async fn a_conversation_at_work_keeps_its_state() {
    let state = WorkflowState::new("flow", async || counting());
    assert_eq!(count(&state, "long").await, ["count:1"]);
    let long = key(&state, "long");
    let turn = state.open(&long, &StopToken::new()).await.unwrap();
    for number in 0..1000 {
        visit(&state, &number.to_string()).await;
    }
    let result = turn.run(|workflow| workflow.run("go".to_owned())).await;
    assert_eq!(texts(&result.unwrap()), ["count:2"]);
    drop(turn);

    visit(&state, "new").await;
    assert_eq!(count(&state, "long").await, ["count:3"]);
}

#[tokio::test]
async fn after_the_work_the_limit_counts_again() {
    let state = WorkflowState::new("flow", async || counting());
    let mut turns = Vec::new();
    for number in 0..1003 {
        let key = key(&state, &number.to_string());
        let turn = state.open(&key, &StopToken::new()).await.unwrap();
        if number < 6 {
            let result = turn.run(|workflow| workflow.run("go".to_owned())).await;
            assert_eq!(texts(&result.unwrap()), ["count:1"]);
        }
        turns.push(turn);
    }
    drop(turns);
    // All 1003 are still here, also the first one.
    assert_eq!(count(&state, "0").await, ["count:2"]);

    // With the new one there are four too many, and they are the oldest: 1 to 4.
    visit(&state, "new").await;
    assert_eq!(count(&state, "5").await, ["count:2"]);
    assert_eq!(count(&state, "4").await, ["count:1"]);
}
