//! Group chat: who has the turn, what each one hears, and an end that always comes.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Message};
use agent_framework_core::{Agent, OwnState as _, Owner, StopToken};
use agent_framework_orchestrations::{
    AgentManager, GROUP_CHAT_EVENT, GroupChatBuilder, GroupChatEvent, GroupChatParticipantMessage,
    GroupChatRequestMessage, GroupChatResponseMessage, RoundRobinManager,
};
use agent_framework_testkit::{ActingAgent, AgentReply, ScriptedAgent, in_time};
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, WorkflowEvent,
};

use crate::common::{done, echo, outputs, pairs, streamed};
use crate::helpers::works;

const LIMIT: &str = "The group chat has reached the maximum number of rounds.";
const SPEAK: &str = r#"{"terminate": false, "reason": "", "next_speaker": "writer"}"#;
const END: &str = r#"{"terminate": "True", "reason": "", "final_message": "the end"}"#;

fn turns<const N: usize>(agents: [&Arc<ScriptedAgent>; N]) -> GroupChatBuilder {
    GroupChatBuilder::new(agents).manager(RoundRobinManager::new)
}

/// Calls of tools, results and thoughts stay with the agent. The others see the texts, and who said them.
#[tokio::test]
async fn nobody_sees_the_private_work_of_another_agent() {
    let works = works("works");
    let hears = echo("hears");
    let workflow = turns([&works, &hears]).max_rounds(2).build().unwrap();
    done(workflow.run("What does Ada get?".to_owned())).await;
    let input = hears.last_input();
    assert_eq!(hears.inputs(), [["What does Ada get?", "I looked it up."]]);
    assert_eq!(input[1].author_name.as_deref(), Some("works"));
    assert_eq!(input[1].contents.len(), 1);
}

/// The next input also gives what came after the last turn of each one: the last answer, and the end of the orchestrator.
#[tokio::test]
async fn a_second_input_tells_everybody_what_they_missed() {
    let (one, two) = (echo("one"), echo("two"));
    let workflow = turns([&one, &two]).max_rounds(1).build().unwrap();
    done(workflow.run("first".to_owned())).await;
    done(workflow.run("second".to_owned())).await;
    assert_eq!(one.inputs(), [vec!["first"], vec![LIMIT, "second"]]);
    let run = workflow.run(Message::user("third"));
    done(run).await;
    assert_eq!(two.runs(), 0);
}

/// The orchestrator keeps the conversation, also when no participant is an agent.
#[test]
fn a_chat_of_executors_belongs_to_the_first_one() {
    let mute = Executor::builder("mute")
        .on(|_: GroupChatParticipantMessage, _: Context| async { Ok(()) })
        .on(|_: GroupChatRequestMessage, _: Context| async { Ok(()) });
    let builder = GroupChatBuilder::new([&mute.build().unwrap()]).manager(RoundRobinManager::new);
    let owners = builder.build().unwrap().owners();
    assert!(Owner::claim(&owners, Some("anna")));
    assert!(!Owner::claim(&owners, Some("ben")));
}

/// An executor that answers three times for one request does not get three turns.
#[tokio::test]
async fn only_the_one_with_the_turn_moves_the_chat_on() {
    type Out = Context<GroupChatResponseMessage>;
    let loud = Executor::builder("loud")
        .on(|_: GroupChatParticipantMessage, _: Context| async { Ok(()) })
        .on(|_: GroupChatRequestMessage, ctx: Out| async move {
            for text in ["a", "b", "c"] {
                let message = Message::assistant(text);
                ctx.send(GroupChatResponseMessage::new(message));
            }
            Ok(())
        });
    let loud = loud.build().unwrap();
    let quiet = echo("quiet");
    let builder = GroupChatBuilder::new([
        (&loud).into(),
        agent_framework_orchestrations::Participant::from(&quiet),
    ]);
    let workflow = builder
        .manager(RoundRobinManager::new)
        .max_rounds(4)
        .build()
        .unwrap();
    let events = streamed(workflow.run("go".to_owned())).await;
    assert_eq!(
        outputs(&events),
        pairs(&[("group_chat_orchestrator", LIMIT)])
    );
    let sent = events.iter().filter_map(|event| match event {
        WorkflowEvent::Custom { name, data, .. } if name == GROUP_CHAT_EVENT => {
            match data.get::<GroupChatEvent>()? {
                GroupChatEvent::RequestSent {
                    round_index,
                    participant_name,
                } => Some((round_index, participant_name)),
                GroupChatEvent::ResponseReceived { .. } => None,
            }
        }
        _ => None,
    });
    let expected = [(0, "loud"), (1, "quiet"), (2, "loud"), (3, "quiet")];
    let expected = expected.map(|(round, name)| (round, name.to_owned()));
    assert_eq!(sent.collect::<Vec<_>>(), expected);
    // The late answers come with the next message.
    assert_eq!(quiet.inputs(), [vec!["go", "a"], vec!["b", "c", "a"]]);
}

fn led(
    manager: &Arc<ScriptedAgent>,
    writer: &Arc<ScriptedAgent>,
    retries: usize,
) -> GroupChatBuilder {
    let manager = Arc::clone(manager);
    GroupChatBuilder::new([writer]).manager(move || {
        let manager: Arc<ScriptedAgent> = Arc::clone(&manager);
        AgentManager::new(manager).retries(retries)
    })
}

/// A failure of the model service sends the same input again. A bad answer gets the reason.
#[tokio::test]
async fn a_manager_tries_again_after_each_kind_of_failure() {
    let manager = ScriptedAgent::new("boss", |run, _| match run {
        1 => AgentReply::from(Error::new(ErrorKind::ChatClient, "busy")),
        2 => "I think the writer should speak.".into(),
        3 => SPEAK.into(),
        _ => END.into(),
    });
    let writer = echo("writer");
    let workflow = led(&manager, &writer, 2).build().unwrap();
    let events = streamed(workflow.run("write".to_owned())).await;
    assert_eq!(outputs(&events), pairs(&[("boss", "the end")]));
    let inputs = manager.inputs();
    assert_eq!(inputs[0], inputs[1]);
    assert_eq!((inputs[0].len(), &*inputs[0][0]), (2, "write"));
    assert!(
        inputs[2][0].starts_with("Your input could not be parsed due to an error: Failed to parse")
    );
    assert_eq!((inputs[3].len(), &*inputs[3][0]), (2, "writer reply"));
}

#[tokio::test]
async fn a_manager_that_never_gives_json_ends_the_run_with_an_error() {
    for (reply, expected) in [
        ("no idea", "Failed to parse agent orchestration output."),
        ("", "Failed to parse agent orchestration output."),
        ("[1, 2]", "Failed to parse agent orchestration output."),
        (
            r#"{"terminate": false, "reason": ""}"#,
            "next_speaker must be provided",
        ),
        (
            r#"{"terminate": "maybe", "reason": ""}"#,
            "must be true or false",
        ),
    ] {
        let manager = ScriptedAgent::saying("boss", reply);
        let workflow = led(&manager, &echo("writer"), 3).build().unwrap();
        let error = in_time(workflow.run("write".to_owned())).await.unwrap_err();
        assert!(error.message().contains(expected), "{error}");
        assert_eq!(manager.runs(), 4);
    }
}

/// The manager goes on with its own session in another process, and does not get a message two times.
#[tokio::test]
async fn a_manager_goes_on_after_a_restart() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let manager = || {
        ScriptedAgent::new("boss", |_, request| {
            let session = request.session.as_ref().unwrap();
            let turn = session.get::<u32>("turn").unwrap().unwrap_or(0) + 1;
            session.set("turn", turn);
            if turn == 1 { SPEAK } else { END }
        })
    };
    let (first, second) = (manager(), manager());
    let build = |manager: &Arc<ScriptedAgent>| {
        let storage: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
        let builder = led(manager, &echo("writer"), 0).checkpoints(storage);
        builder.with_request_info().build().unwrap()
    };
    let result = done(build(&first).run("write".to_owned())).await;
    let asked = result.requests()[0].request_id.clone();
    let saved = storage.latest("GroupChat").await.unwrap().unwrap();

    let run = build(&second).resume().checkpoint(saved.checkpoint_id);
    let yes = agent_framework_orchestrations::AgentRequestInfoResponse::approve();
    let events = streamed(run.answer(asked, yes)).await;
    assert_eq!(outputs(&events), pairs(&[("boss", "the end")]));
    assert_eq!((first.runs(), second.runs()), (1, 1));
    assert_eq!(second.inputs()[0][0], "writer reply");
}

/// A stop ends the agent that speaks and the manager.
#[tokio::test]
async fn a_stop_reaches_the_speaker_and_the_manager() {
    let silent = ScriptedAgent::saying("boss", AgentReply::Silent);
    let speaker = ScriptedAgent::saying("writer", AgentReply::Silent);
    let speaks = ScriptedAgent::saying("boss", SPEAK);
    for (manager, waits) in [(&silent, &silent), (&speaks, &speaker)] {
        let token = StopToken::new();
        let run = led(manager, &speaker, 5)
            .build()
            .unwrap()
            .run("write".to_owned());
        let run = tokio::spawn(run.stop(&token).into_future());
        while waits.open_runs() == 0 {
            tokio::task::yield_now().await;
        }
        token.stop("enough");
        let error = in_time(run).await.unwrap().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert_eq!(waits.open_runs(), 0);
    }
}

/// A server asks for it, and nobody can see the manager in the graph.
#[test]
fn the_workflow_names_the_agent_of_the_manager() {
    let boss = ActingAgent::saying(END).remembering();
    let leader: Arc<dyn Agent> = Arc::new(boss.clone());
    let builder = GroupChatBuilder::new([&echo("writer")]);
    let builder = builder.manager(move || AgentManager::new(Arc::clone(&leader)));
    let workflow = builder.build().unwrap();
    assert_eq!(workflow.agents().len(), 2);
    let memory = &boss.state_ids()[0];
    assert!(workflow.state_ids().contains(memory));
}
