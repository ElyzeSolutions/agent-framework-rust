//! An answer of a person is for one call of one question, and it counts one time.

use agent_framework_core::AgentExt;
use agent_framework_core::Session;
use agent_framework_core::types::Message;
use agent_framework_core::types::{Content, ErrorKind, Role};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_testkit::in_time;
use serde_json::Value;

use crate::approvals::{Scene, answered, call_of, questions};
use crate::common::{FakeCopilot, Step, asks, calls, idle, message, own_tool, shell};
use crate::{Runs, delete, file};

/// Copilot asks whether it may delete a file, and then it calls the tool.
fn turn(question: &str, asked: &str, called: &str, name: &str) -> Vec<Step> {
    let input = file(name);
    vec![
        asks(question, &own_tool(asked, "delete", &input)).into(),
        calls(called, "delete", &input).into(),
        message("Done.").into(),
        idle().into(),
    ]
}

/// The question has the same id as the call. It is still the question about this call only.
#[tokio::test(start_paused = true)]
async fn an_answer_is_for_the_call_of_the_question() {
    for (called, runs) in [("2", 0), ("1", 1)] {
        let scene = Scene::new([turn("call-1", "call-1", called, "a.txt")]);
        let pending = questions(&scene.run("Delete a.txt").await);
        assert_eq!(call_of(&pending[0]).call_id, "call-1");
        scene.run(answered(&pending[0], true)).await;
        assert_eq!(scene.runs(), runs);
    }
}

/// Copilot uses the ids again. The old answer was for the old question only.
#[tokio::test(start_paused = true)]
async fn an_answer_is_not_for_a_later_question_with_the_same_id() {
    // Also not when the later call has the same arguments.
    for name in ["b.txt", "a.txt"] {
        let turns = [
            turn("q-1", "call-1", "1", "a.txt"),
            turn("q-1", "call-1", "1", name),
        ];
        let mut scene = Scene::new(turns);
        let first = questions(&scene.run("Delete a.txt").await);
        let yes = answered(&first[0], true);
        scene.run(yes.clone()).await;
        assert_eq!(scene.runs(), 1);
        let second = questions(&scene.run("Delete it").await);
        // The caller can keep the session as JSON in between.
        let saved = serde_json::to_string(&scene.session).unwrap();
        scene.session = serde_json::from_str(&saved).unwrap();
        let error = scene.try_run(yes).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        assert_eq!(scene.fake.answers("q-1").len(), 1);
        // The new question still waits.
        scene.run(answered(&second[0], true)).await;
        assert_eq!(scene.runs(), 2);
    }
}

/// Copilot asks two times with the same id. For it, only the new question waits.
#[tokio::test(start_paused = true)]
async fn a_question_takes_the_place_of_one_with_the_same_id() {
    let ask = |command| Step::Post(asks("q-1", &shell("call-1", &[command])));
    let scene = Scene::new([vec![
        ask("ls"),
        ask("rm"),
        Step::Until("q-1".to_owned()),
        message("Done.").into(),
        idle().into(),
    ]]);
    let open = questions(&scene.run("Clean up").await);
    assert_eq!(open.len(), 1);
    let arguments = call_of(&open[0]).arguments.as_ref().unwrap().to_map();
    assert_eq!(arguments["fullCommandText"], "rm");
    scene.run(answered(&open[0], true)).await;
    assert_eq!(scene.fake.answers("q-1").len(), 1);
}

/// Copilot does not say which call the question is about. The answer is for one call with this tool and these arguments.
#[tokio::test(start_paused = true)]
async fn an_answer_to_a_question_without_a_call_id_counts_one_time() {
    let mut question = own_tool("", "delete", &file("a.txt"));
    question.as_object_mut().unwrap().remove("toolCallId");
    // Also with a function that leaves each question to the person.
    for has_function in [false, true] {
        let ask = |id: &str, call: &str| asks(id, &own_tool(call, "delete", &file("a.txt")));
        let steps = [
            Step::Say(asks("q-1", &question)),
            Step::Say(ask("q-2", "call-1")),
            Step::Say(calls("1", "delete", &file("a.txt"))),
            Step::Say(ask("q-3", "call-2")),
            message("Done.").into(),
            idle().into(),
        ];
        let fake = FakeCopilot::new([steps]);
        let options = CopilotOptions::default();
        let options = if has_function {
            options.with_permissions(|_| std::future::ready(Ok(None)))
        } else {
            options
        };
        let runs = Runs::default();
        let agent = fake.builder().options(options).tools(delete(&runs));
        let (agent, session) = (agent.build().unwrap(), Session::new());
        let answer = in_time(agent.run("Delete a.txt").session(&session)).await;
        let first = questions(&answer.unwrap());
        assert_eq!(call_of(&first[0]).call_id, "");
        let yes = answered(&first[0], true);
        let answer = in_time(agent.run(yes).session(&session)).await.unwrap();
        assert_eq!(fake.answer("q-2")["kind"], "approve-once");
        assert_eq!(runs.lock().unwrap().len(), 1);
        // The next call is a new question.
        assert_eq!(call_of(&questions(&answer)[0]).call_id, "call-2");
        assert_eq!(fake.answers("q-3"), Vec::<Value>::new());
    }
}

#[tokio::test(start_paused = true)]
async fn answers_that_contradict_each_other_change_nothing() {
    let scene = Scene::new([turn("q-1", "call-1", "1", "a.txt")]);
    let open = questions(&scene.run("Delete a.txt").await);
    let answer = |approved| open[0].to_approval_response(approved).unwrap();
    let both = |answers: Vec<Content>| Message::new(Role::USER, answers);
    let error = scene.try_run(both(vec![answer(true), answer(false)])).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(scene.fake.answers("q-1").len(), 0);
    // The same answer two times is one answer.
    scene.run(both(vec![answer(true), answer(true)])).await;
    assert_eq!(scene.runs(), 1);
}
