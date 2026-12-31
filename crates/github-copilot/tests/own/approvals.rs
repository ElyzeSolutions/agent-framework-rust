//! A question that waits for a person until the next run.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, Content, ErrorKind, FinishReason, FunctionCall, Message, Result, Role,
};
use agent_framework_core::{AgentExt, IntoMessages, Session, keys};
use agent_framework_github_copilot::{CopilotOptions, GitHubCopilotAgent};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::common::{
    FakeCopilot, Step, asks, calls, completes, delta, idle, message, own_tool, shell, stream,
    tool_names,
};
use crate::{Runs, delete, file};

pub struct Scene {
    pub fake: FakeCopilot,
    pub agent: GitHubCopilotAgent,
    pub session: Session,
    runs: Runs,
}

impl Scene {
    pub fn new<T: IntoIterator<Item = Step>>(turns: impl IntoIterator<Item = T>) -> Self {
        let fake = FakeCopilot::new(turns);
        let runs = Runs::default();
        let agent = fake.builder().tools(delete(&runs)).build().unwrap();
        Self {
            fake,
            agent,
            session: Session::new(),
            runs,
        }
    }

    pub async fn try_run(&self, input: impl IntoMessages) -> Result<AgentResponse> {
        in_time(self.agent.run(input).session(&self.session)).await
    }

    pub async fn run(&self, input: impl IntoMessages) -> AgentResponse {
        self.try_run(input).await.unwrap()
    }

    pub fn runs(&self) -> usize {
        self.runs.lock().unwrap().len()
    }
}

/// Copilot wants to delete `a.txt`, and then it calls the tool with this file.
fn wants_to_delete(called: &str) -> Vec<Step> {
    vec![
        delta("Let me see. ").into(),
        asks("q-1", &own_tool("call-1", "delete", &file("a.txt"))).into(),
        calls("1", "delete", &file(called)).into(),
        message("Done.").into(),
        idle().into(),
    ]
}

/// Copilot wants to run a command of its own.
fn wants_to_run() -> Vec<Step> {
    vec![
        asks("q-1", &shell("call-1", &["rm"])).into(),
        message("Done.").into(),
        idle().into(),
    ]
}

pub fn questions(answer: &AgentResponse) -> Vec<Content> {
    answer.user_input_requests().cloned().collect()
}

pub fn call_of(question: &Content) -> &FunctionCall {
    let request = question.as_approval_request().unwrap();
    request.function_call.as_function_call().unwrap()
}

pub fn answered(question: &Content, approved: bool) -> Message {
    let answer = question.to_approval_response(approved).unwrap();
    Message::new(Role::USER, vec![answer])
}

#[tokio::test(start_paused = true)]
async fn a_call_waits_in_the_session_and_runs_after_a_yes() {
    let scene = Scene::new([wants_to_delete("a.txt")]);
    let answer = scene.run("Delete a.txt").await;
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
    let questions = questions(&answer);
    assert_eq!(questions.len(), 1);
    let call = call_of(&questions[0]);
    assert_eq!((call.name.as_str(), call.hosted), ("delete", false));
    assert_eq!(scene.runs(), 0);
    // The caller can keep the session as JSON in between.
    let saved = serde_json::to_value(&scene.session).unwrap();
    let waiting = &saved["state"][keys::APPROVALS]["pending_approval_requests"];
    // The ids of Copilot can come again, so the request has its own.
    let id = &questions[0].as_approval_request().unwrap().id;
    assert_eq!(waiting[0]["id"], *id);
    assert!(id != "q-1" && id != "call-1");

    let answer = scene.run(answered(&questions[0], true)).await;
    assert_eq!(answer.text(), "Done.");
    assert_eq!(scene.runs(), 1);
    assert_eq!(scene.fake.answer("1")["textResultForLlm"], "deleted");
    assert_eq!(
        scene.fake.answers("q-1"),
        [json!({ "kind": "approve-once" })]
    );
    assert_eq!(scene.fake.resumed()["continuePendingWork"], true);
    assert_eq!(tool_names(&scene.fake.resumed()), ["delete"]);
    // The answer is no new message for Copilot.
    assert_eq!(scene.fake.prompts(), ["Delete a.txt"]);
    assert!(!scene.session.contains(keys::APPROVALS));
}

#[tokio::test(start_paused = true)]
async fn a_question_about_a_command_shows_everything_that_copilot_says() {
    let scene = Scene::new([wants_to_run()]);
    let answer = scene.run("Delete a.txt").await;
    let questions = questions(&answer);
    let call = call_of(&questions[0]);
    // The framework never runs this call itself.
    assert_eq!((call.name.as_str(), call.hosted), ("shell", true));
    let arguments = call.arguments.as_ref().unwrap().to_map();
    assert_eq!(arguments["fullCommandText"], "rm");
    scene.run(answered(&questions[0], true)).await;
    assert_eq!(scene.fake.answer("q-1")["kind"], "approve-once");
}

#[tokio::test(start_paused = true)]
async fn a_no_reaches_copilot_and_nothing_runs() {
    let scene = Scene::new([wants_to_delete("a.txt")]);
    let answer = scene.run("Delete a.txt").await;
    scene.run(answered(&questions(&answer)[0], false)).await;
    let refused = scene.fake.answer("q-1");
    assert_eq!(refused["kind"], "reject");
    let text = "Error: Tool call invocation was rejected by user.";
    assert_eq!(refused["feedback"], text);
    // Also when the program calls anyway.
    assert_eq!(scene.fake.answer("1")["error"], "approval_denied");
    assert_eq!(scene.runs(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_yes_is_only_for_the_call_that_waited() {
    let scene = Scene::new([wants_to_delete("b.txt")]);
    let answer = scene.run("Delete a.txt").await;
    scene.run(answered(&questions(&answer)[0], true)).await;
    assert_eq!(scene.fake.answer("1")["error"], "approval_denied");
    assert_eq!(scene.runs(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_yes_counts_one_time() {
    let mut turn = wants_to_delete("a.txt");
    let again = calls("1", "delete", &file("a.txt"));
    turn.insert(3, again.into());
    let scene = Scene::new([turn]);
    let answer = scene.run("Delete a.txt").await;
    let yes = answered(&questions(&answer)[0], true);
    scene.run(yes.clone()).await;
    let answers = scene.fake.answers("1");
    assert_eq!(answers[0]["resultType"], "success");
    assert_eq!(answers[1]["error"], "approval_denied");
    assert_eq!(scene.runs(), 1);

    let error = scene.try_run(yes).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(scene.fake.answers("q-1").len(), 1);
}

#[tokio::test]
async fn a_tool_that_needs_a_person_never_runs_without_one() {
    // This program does not ask before it calls.
    let turn: Vec<Step> = vec![calls("1", "delete", &file("a.txt")).into(), idle().into()];
    let scene = Scene::new([turn]);
    scene.run("Delete a.txt").await;
    assert_eq!(scene.fake.answer("1")["error"], "approval_denied");
    assert_eq!(scene.runs(), 0);
}

#[tokio::test(start_paused = true)]
async fn an_answer_to_another_question_changes_nothing() {
    let scene = Scene::new([wants_to_delete("a.txt")]);
    let answer = scene.run("Delete a.txt").await;
    let forged = Content::approval_response("q-1", true, None);
    let forged = Message::new(Role::USER, vec![forged]);
    let error = scene.try_run(forged).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    // Without the session nothing counts, also not the right id.
    let yes = answered(&questions(&answer)[0], true);
    let error = in_time(scene.agent.run(yes.clone())).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(scene.fake.answers("q-1").len(), 0);

    scene.run(yes).await;
    assert_eq!(scene.runs(), 1);
}

#[tokio::test]
async fn without_a_session_nobody_is_asked() {
    let scene = Scene::new([wants_to_run()]);
    let answer = in_time(scene.agent.run("Delete a.txt")).await.unwrap();
    assert_eq!(questions(&answer).len(), 0);
    assert_eq!(scene.fake.answer("q-1")["kind"], "user-not-available");
}

#[tokio::test(start_paused = true)]
async fn a_new_message_ends_the_question_that_waited() {
    let scene = Scene::new([
        wants_to_delete("a.txt"),
        vec![message("Fine.").into(), idle().into()],
    ]);
    scene.run("Delete a.txt").await;
    let answer = scene.run("Leave it.").await;
    let refused = scene.fake.answer("q-1");
    assert_eq!(refused["kind"], "reject");
    let text = "The person did not allow this call and sent a new message.";
    assert_eq!(refused["feedback"], text);
    assert_eq!(scene.fake.prompts(), ["Delete a.txt", "Leave it."]);
    assert!(answer.text().ends_with("Fine."), "{}", answer.text());
    assert_eq!(scene.runs(), 0);
    assert!(!scene.session.contains(keys::APPROVALS));
}

#[tokio::test(start_paused = true)]
async fn questions_side_by_side_wait_together() {
    let ask = |id: &str| Step::Post(asks(id, &shell(&format!("call-{id}"), &["rm"])));
    let scene = Scene::new([vec![
        ask("a"),
        ask("b"),
        Step::Until("a".to_owned()),
        completes("call-a", "").into(),
        Step::Until("b".to_owned()),
        message("Done.").into(),
        idle().into(),
    ]]);
    let both = questions(&scene.run("Delete all").await);
    assert_eq!(both.len(), 2);

    // The other one still waits.
    let answer = scene.run(answered(&both[0], true)).await;
    assert_eq!(questions(&answer), both[1..]);
    // Nothing new: the run gives it back, and Copilot hears nothing.
    let old = Message::new(Role::USER, vec![both[1].clone()]);
    let answer = scene.run(old).await;
    assert_eq!(questions(&answer), both[1..]);
    assert_eq!(scene.fake.sent("session.resume").len(), 1);

    let answer = scene.run(answered(&both[1], false)).await;
    assert_eq!(answer.text(), "Done.");
    assert_eq!(scene.fake.answers("a").len(), 1);
    assert_eq!(scene.fake.answer("b")["kind"], "reject");
}

#[tokio::test(start_paused = true)]
async fn a_stream_ends_with_the_question() {
    let scene = Scene::new([wants_to_delete("a.txt")]);
    let run = scene.agent.run("Delete a.txt").session(&scene.session);
    let (parts, answer) = in_time(stream(run)).await.unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].text(), "Let me see. ");
    assert!(parts[1].contents[0].as_approval_request().is_some());
    assert_eq!(questions(&answer).len(), 1);
}

/// Another program does not know the question, for example after a restart without its files.
#[tokio::test(start_paused = true)]
async fn a_yes_that_copilot_does_not_wait_for_is_an_error() {
    let scene = Scene::new([wants_to_delete("a.txt")]);
    let answer = scene.run("Delete a.txt").await;
    let yes = answered(&questions(&answer)[0], true);
    scene.agent.stop().await;
    let error = scene.try_run(yes.clone()).await.unwrap_err();
    assert!(error.message().contains("does not wait"), "{error}");
    // Nobody can use it later.
    let error = scene.try_run(yes).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(scene.runs(), 0);
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_ends_forgets_its_questions() {
    let ask = Step::Post(asks("q-1", &shell("call-1", &["rm"])));
    let scene = Scene::new([vec![ask, message("Done.").into(), idle().into()]]);
    let answer = scene.run("Delete a.txt").await;
    assert_eq!(answer.text(), "Done.");
    assert_eq!(questions(&answer).len(), 0);
    assert!(!scene.session.contains(keys::APPROVALS));
}

#[tokio::test(start_paused = true)]
async fn the_question_of_another_agent_stays_in_the_session() {
    let scene = Scene::new([wants_to_run()]);
    let call = Content::function_call("q-1", "pay", "{}");
    let other = serde_json::to_value(Content::approval_request("other", call)).unwrap();
    let record = json!({ "pending_approval_requests": [other], "rules": [] });
    scene.session.set(keys::APPROVALS, record.clone());
    let question = questions(&scene.run("Hi").await);
    scene.run(answered(&question[0], true)).await;
    assert_eq!(scene.session.state().unwrap()[keys::APPROVALS], record);
}

#[tokio::test(start_paused = true)]
async fn a_function_can_leave_a_question_for_a_person() {
    let fake = FakeCopilot::new([[
        asks("q-1", &shell("call-1", &["ls"])),
        asks("q-2", &shell("call-2", &["rm"])),
        idle(),
    ]]);
    let options = CopilotOptions::default().with_permissions(|question| {
        let text = Value::from(&question.data)["fullCommandText"].clone();
        let is_safe = text == "ls";
        std::future::ready(Ok(is_safe.then(crate::decisions::once)))
    });
    let agent = fake.builder().options(options).build().unwrap();
    let run = agent.run("Clean up");
    let answer = in_time(run.session(&Session::new())).await.unwrap();
    assert_eq!(fake.answer("q-1")["kind"], "approve-once");
    assert_eq!(fake.answers("q-2").len(), 0);
    let questions = questions(&answer);
    assert_eq!(questions.len(), 1);
    assert_eq!(call_of(&questions[0]).call_id, "call-2");
}

/// The hook of the caller says yes before Copilot asks, so the tool runs at once.
#[tokio::test]
async fn a_yes_of_a_hook_of_the_sdk_is_enough() {
    let fake = FakeCopilot::saying([
        Step::Hook("delete", file("a.txt")),
        asks("q-1", &own_tool("call-1", "delete", &file("a.txt"))).into(),
        calls("1", "delete", &file("a.txt")).into(),
        idle().into(),
    ]);
    let options = CopilotOptions::default()
        .with_session(|session| session.hooks.handlers = Some(Arc::new(crate::decisions::Yes)));
    let runs = Runs::default();
    let agent = fake.builder().options(options).tools(delete(&runs));
    in_time(agent.build().unwrap().run("Hi")).await.unwrap();
    assert_eq!(fake.answer("q-1")["kind"], "approve-once");
    assert_eq!(fake.answer("1")["textResultForLlm"], "deleted");
    assert_eq!(runs.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_question_says_which_arguments_the_program_sets() {
    let mut scene = Scene::new([wants_to_delete("a.txt")]);
    let delete = delete(&scene.runs);
    let delete = delete.change(|spec| spec.forced_arguments = ["file".to_owned()].into());
    scene.agent = scene.fake.builder().tools(delete).build().unwrap();
    let questions = questions(&scene.run("Delete a.txt").await);
    let forced: Vec<_> = questions[0].forced_arguments().collect();
    assert_eq!(forced, ["file"]);
}
