//! Workflows whose runs differ, stream or stop.

use std::sync::atomic::Ordering;

use agent_framework_core::StopToken;
use agent_framework_core::types::{AgentResponseUpdate, ErrorKind, Message};
use agent_framework_evaluation::RunStatus;
use agent_framework_workflows::evaluation::{WorkflowEvaluation, overall_item};
use agent_framework_workflows::{Context, Executor, WorkflowBuilder, WorkflowEvent};

use crate::scored::{Recorder, Speaker, chain, completed, done, invoked, output};

/// Has an output only for a loud question.
fn picky() -> Executor {
    let handler = async |text: String, ctx: Context<(), String>| {
        if text.ends_with('!') {
            ctx.output(text);
        }
        Ok(())
    };
    Executor::function("picky", handler).unwrap()
}

#[tokio::test]
async fn a_run_without_an_output_does_not_disappear_from_the_results() {
    let workflow = WorkflowBuilder::new(picky()).build().unwrap();
    let evaluation = WorkflowEvaluation::new(&workflow, ["Yes!", "no"]);
    let results = evaluation
        .evaluator(Recorder::default())
        .run()
        .await
        .unwrap();
    assert_eq!(results[0].status, RunStatus::PARTIAL);
    assert!(!results[0].all_passed());
    let error = results[0].ensure_passed().unwrap_err();
    assert!(error.message().contains("1 of 2 runs"), "{error}");
}

#[tokio::test]
async fn each_run_can_have_a_new_workflow() {
    let agent = Speaker::new("agent", "Hi", Vec::new());
    let count = std::sync::atomic::AtomicUsize::new(0);
    let workflow = chain(&[&agent]);
    let results = WorkflowEvaluation::new(&workflow, ["A", "B"])
        .new_for_each_run(|| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(chain(&[&agent]))
        })
        .evaluator(Recorder::default())
        .evaluator(Recorder::default())
        .repetitions(2)
        .run()
        .await
        .unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 4);
    assert_eq!(results.len(), 2);
    for result in &results {
        assert_eq!(
            (result.passed(), result.sub_results["agent"].passed()),
            (4, 4)
        );
    }
}

#[tokio::test]
async fn a_stop_ends_the_evaluation_before_the_next_run() {
    let agent = Speaker::new("agent", "Hi", Vec::new());
    let token = StopToken::new();
    token.stop("enough");
    let workflow = chain(&[&agent]);
    let recorder = Recorder::default();
    let made = std::sync::atomic::AtomicUsize::new(0);
    let evaluation = WorkflowEvaluation::new(&workflow, ["A"]).stop(&token);
    let error = evaluation
        .new_for_each_run(|| {
            made.fetch_add(1, Ordering::SeqCst);
            Ok(chain(&[&agent]))
        })
        .evaluator(recorder.clone())
        .run()
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(made.load(Ordering::SeqCst), 0);
    assert_eq!(agent.runs.load(Ordering::SeqCst), 0);
    assert_eq!(recorder.runs().len(), 0);
}

#[test]
fn the_parts_of_a_streamed_answer_are_one_answer() {
    let part = |executor: &str, answer: &str, text: &str| WorkflowEvent::Output {
        executor_id: executor.into(),
        data: agent_framework_workflows::DataValue::new(AgentResponseUpdate {
            response_id: Some(answer.to_owned()),
            contents: vec![text.into()],
            ..AgentResponseUpdate::default()
        }),
    };
    let events = [
        invoked("writer", "Hello".to_owned()),
        part("writer", "1", "Old answer"),
        part("writer", "2", "New "),
        part("other", "9", "noise"),
        part("writer", "2", "answer"),
    ];
    let item = overall_item(&events).unwrap().unwrap();
    assert_eq!(item.response(), "New answer");
}

#[test]
fn an_output_with_the_whole_conversation_has_the_question_one_time() {
    let whole = vec![
        Message::system("Be nice"),
        Message::user("Hello"),
        Message::assistant("Hi"),
    ];
    let events = [
        invoked("a", "Hello".to_owned()),
        completed("a", done("a", Vec::new(), &["Hello"])),
        output(whole),
    ];
    let item = overall_item(&events).unwrap().unwrap();
    assert_eq!(item.conversation().len(), 2);
    assert_eq!(
        (item.query(), item.response()),
        ("Hello".to_owned(), "Hi".to_owned())
    );
}
