//! Magentic: what the team hears, questions of a participant, failures of the manager, and an end that always comes.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, Message};
use agent_framework_core::{Agent, StopToken};
use agent_framework_orchestrations::{
    GROUP_CHAT_EVENT, GroupChatEvent, MagenticBuilder, StandardMagenticManager,
};
use agent_framework_testkit::{ActingAgent, AgentReply, ScriptedAgent, in_time};
use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage, WorkflowEvent};

use crate::common::{done, echo, outputs, pairs, streamed};
use crate::helpers::{all_run, careful, works};

/// The answer about the progress as a model writes it that thinks in Python.
fn next(speaker: &str, say: &str) -> String {
    format!(
        "{{'is_request_satisfied': {{'answer': False, 'reason': 'It isn\\'t'}}, \
        'is_in_loop': {{'answer': False, 'reason': None}}, \
        'is_progress_being_made': {{'answer': True, 'reason': ''}}, \
        'next_speaker': {{'answer': '{speaker}', 'reason': ''}}, \
        'instruction_or_question': {{'answer': '{say}', 'reason': ''}},}}"
    )
}

const SATISFIED: &str = r#"{"is_request_satisfied": {"answer": true, "reason": ""}, "is_in_loop": {"answer": false, "reason": ""},
    "is_progress_being_made": {"answer": true, "reason": ""}}"#;

/// Answers the first questions of the manager with these texts. The last text comes again and again.
fn boss<const N: usize>(answers: [&str; N]) -> Arc<ScriptedAgent> {
    let answers = answers.map(str::to_owned);
    ScriptedAgent::new("boss", move |run, _| answers[run.min(N) - 1].clone())
}

fn team<const N: usize>(
    manager: &Arc<ScriptedAgent>,
    agents: [&Arc<ScriptedAgent>; N],
) -> MagenticBuilder {
    let manager: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(manager);
    MagenticBuilder::new(agents).manager_agent(manager)
}

/// Calls of tools, results and thoughts stay with the agent. The others and the manager see the text, and who said it.
#[tokio::test]
async fn nobody_sees_the_private_work_of_another_agent() {
    let (reads, hears) = (works("reads"), echo("hears"));
    let (first, second) = (next("reads", "look"), next("hears", "write"));
    let manager = boss(["facts", "plan", &first, &second, SATISFIED, "the end"]);
    let workflow = team(&manager, [&reads, &hears]).build().unwrap();
    let events = streamed(workflow.run("What does Ada get?".to_owned())).await;
    assert_eq!(
        outputs(&events),
        pairs(&[("magentic_orchestrator", "the end")])
    );
    // Neither the question for the first agent nor its work comes to the second one.
    assert_eq!(reads.inputs(), [["look"]]);
    assert_eq!(hears.inputs(), [["I looked it up.", "write"]]);
    let hearers = [hears.last_input(), manager.last_input()];
    for input in hearers {
        let said = input.iter().find(|one| one.text() == "I looked it up.");
        let said = said.unwrap();
        assert_eq!(said.author_name.as_deref(), Some("reads"));
        assert!(input.iter().all(|one| one.contents.len() == 1));
        assert!(input.iter().all(|one| !one.text().contains("12345")));
    }
}

/// A stream names the executor for each part, and says who has the turn.
#[tokio::test]
async fn a_stream_says_who_speaks() {
    let (one, two) = (echo("one"), echo("two"));
    let (first, second) = (next("two", "go"), next("one", "go"));
    let manager = boss(["facts", "plan", &first, &second, SATISFIED, "the end"]);
    let builder = team(&manager, [&one, &two]).output_from_all();
    let events = streamed(builder.build().unwrap().run("work".to_owned())).await;
    let expected = [
        ("two", "two reply"),
        ("one", "one reply"),
        ("magentic_orchestrator", "the end"),
    ];
    assert_eq!(outputs(&events), pairs(&expected));
    let turns = events.iter().filter_map(|event| match event {
        WorkflowEvent::Custom { name, data, .. } if name == GROUP_CHAT_EVENT => {
            Some(match data.get::<GroupChatEvent>()? {
                GroupChatEvent::RequestSent {
                    round_index,
                    participant_name,
                } => format!("{round_index} asks {participant_name}"),
                GroupChatEvent::ResponseReceived {
                    round_index,
                    participant_name,
                } => format!("{round_index} heard {participant_name}"),
                other => panic!("{other:?} is new"),
            })
        }
        _ => None,
    });
    let expected = ["0 asks two", "1 heard two", "1 asks one", "2 heard one"];
    assert_eq!(turns.collect::<Vec<_>>(), expected);
}

/// The question of a participant goes on in another process. The manager there knows its facts and its plan.
#[tokio::test]
async fn a_question_of_a_participant_goes_on_after_a_restart() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = |manager: &Arc<ScriptedAgent>| {
        let storage: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
        let (mails, hears) = (careful("mails"), echo("hears"));
        let builder = team(manager, [&mails, &hears]).max_stalls(0);
        builder.checkpoints(storage).build().unwrap()
    };
    let first = boss(["old facts", "old plan", &next("mails", "send it")]);
    let result = done(build(&first).run("write to Ada".to_owned())).await;
    let request = result.requests()[0].clone();
    assert_eq!(first.runs(), 3);

    let stalled = next("hears", "").replace("'answer': True", "'answer': False");
    let second = boss([&stalled, "new facts", "new plan", SATISFIED, "the end"]);
    let question: Content = request.data.get().unwrap();
    let saved = storage.latest("Magentic").await.unwrap().unwrap();
    let run = build(&second).resume().checkpoint(saved.checkpoint_id);
    let answer = question.to_approval_response(true).unwrap();
    let events = streamed(run.answer(request.request_id, answer)).await;
    assert_eq!(
        outputs(&events),
        pairs(&[("magentic_orchestrator", "the end")])
    );
    let inputs = second.inputs();
    let look = &inputs[0];
    assert_eq!(look[look.len() - 2], "mail is sent");
    let facts = inputs[1].last().unwrap();
    assert!(facts.contains("old facts"), "{facts}");
}

/// A stop ends the manager or the participant that works.
#[tokio::test]
async fn a_stop_reaches_the_manager_and_the_participant() {
    let silent = ScriptedAgent::saying("boss", AgentReply::Silent);
    let speaks = boss(["facts", "plan", &next("worker", "go")]);
    let worker = ScriptedAgent::saying("worker", AgentReply::Silent);
    for (manager, waits) in [(&silent, &silent), (&speaks, &worker)] {
        let token = StopToken::new();
        let workflow = team(manager, [&worker]).build().unwrap();
        let run = workflow.run("work".to_owned()).stop(&token);
        let run = tokio::spawn(run.into_future());
        all_run(&[waits]).await;
        token.stop("enough");
        let error = in_time(run).await.unwrap().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert_eq!(waits.open_runs(), 0);
    }
}

/// A manager that never writes the wanted JSON, or that has no service, does not begin again for ever, also without any limit.
#[tokio::test]
async fn a_manager_that_cannot_look_at_the_progress_ends_the_run() {
    let busy = |run: usize| match run {
        // The facts and the plan, at the start and after each failure.
        1 | 2 | 4 | 5 | 7 | 8 => AgentReply::from("text"),
        _ => Error::new(ErrorKind::ChatClient, "busy").into(),
    };
    let busy = ScriptedAgent::new("boss", move |run, _| busy(run));
    let words = boss(["no idea"]);
    for (manager, runs, expected) in [
        (&busy, 9, "busy"),
        (&words, 9, "Progress ledger parse failed after 1 attempt(s)"),
    ] {
        let agent: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(manager);
        let make = move || StandardMagenticManager::new(Arc::clone(&agent)).progress_attempts(1);
        let worker = echo("worker");
        let builder = MagenticBuilder::new([&worker]).manager(make);
        let workflow = builder.max_rounds(None).max_resets(None).build().unwrap();
        let run = workflow.run("work".to_owned());
        let error = in_time(run).await.unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        assert_eq!((manager.runs(), worker.runs()), (runs, 0));
    }
}

/// A participant that fails ends the run with its error, and the manager does not go on.
#[tokio::test]
async fn a_participant_that_fails_ends_the_run() {
    let manager = boss(["facts", "plan", &next("worker", "go")]);
    let worker = Error::new(ErrorKind::ChatClient, "no service");
    let worker = ScriptedAgent::saying("worker", worker);
    let workflow = team(&manager, [&worker]).build().unwrap();
    let error = in_time(workflow.run("work".to_owned())).await.unwrap_err();
    assert!(error.to_string().contains("no service"), "{error}");
    assert_eq!((manager.runs(), worker.runs()), (3, 1));
}

/// The usual limit ends a team that always believes in its progress.
#[tokio::test]
async fn a_team_without_an_end_stops_at_the_usual_limit() {
    let manager = boss(["facts", "plan", &next("worker", "go")]);
    let worker = echo("worker");
    let workflow = team(&manager, [&worker]).build().unwrap();
    let events = streamed(workflow.run("work".to_owned())).await;
    let limit = "Workflow terminated due to reaching maximum round count.";
    assert_eq!(outputs(&events), pairs(&[("magentic_orchestrator", limit)]));
    assert_eq!(worker.runs(), 50);
}

/// A task with braces and with the names of our places stays as it is.
#[tokio::test]
async fn the_text_of_a_person_is_not_a_template() {
    let manager = boss(["{plan} {{x}}", "plan", SATISFIED, "the end"]);
    let workflow = team(&manager, [&echo("worker")]).build().unwrap();
    let task = "Say {team} and {names} and {";
    done(workflow.run(Message::user(task))).await;
    let inputs = manager.inputs();
    let look = inputs[2].join("\n");
    assert!(
        look.contains(task) && look.contains("{plan} {{x}}"),
        "{look}"
    );
}

/// A server asks for it, and nobody can see the manager in the graph.
#[test]
fn the_workflow_names_the_agent_of_the_manager() {
    let boss = ActingAgent::saying("ok").remembering();
    let builder = MagenticBuilder::new([&echo("writer")]);
    let workflow = builder.manager_agent(Arc::new(boss.clone())).build();
    let memory = &boss.state_ids()[0];
    assert!(workflow.unwrap().state_ids().contains(memory));
}
