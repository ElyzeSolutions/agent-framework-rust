//! A call that waits for a person until the next run.

use std::sync::{Arc, Mutex};

use agent_framework_claude::{ClaudeAgent, ClaudeOptions, PermissionAnswer, structured_output};
use agent_framework_core::types::{
    AgentResponse, Content, ErrorKind, JsonMap, Message, Role, SET_BY_THE_PROGRAM,
};
use agent_framework_core::{AgentExt, Session, Tool, keys};
use agent_framework_testkit::{in_time, tool};
use serde_json::{Value, json};

use crate::fake::{FakeClaude, Script, asks, calls, options, result, result_text, to_tools, turn};

const DELETE: &str = "mcp___agent_framework_tools__delete";

/// The hook before a call.
fn before(id: &str, tool: &str, input: &Value) -> Value {
    let input = json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input, "tool_use_id": "call-1" });
    asks(
        id,
        &json!({ "subtype": "hook_callback", "callback_id": "hook_0", "input": input }),
    )
}

/// Claude Code asks for one of its own tools.
fn may(id: &str, tool: &str, input: &Value) -> Value {
    asks(
        id,
        &json!({ "subtype": "can_use_tool", "tool_name": tool, "input": input, "tool_use_id": "call-1" }),
    )
}

/// The end of a program that laid a call aside.
fn waits(tool: &str, input: &Value) -> Value {
    let call = json!({ "id": "call-1", "name": tool, "input": input });
    result(
        "s-1",
        &json!({ "stop_reason": "tool_deferred", "deferred_tool_use": call }),
    )
}

/// What the hook said.
fn verdict(answer: &Value) -> &str {
    let output = &answer["response"]["hookSpecificOutput"];
    output["permissionDecision"].as_str().unwrap_or("nothing")
}

fn file(name: &str) -> Value {
    json!({ "file": name })
}

struct Scene {
    fake: FakeClaude,
    agent: ClaudeAgent,
    session: Session,
    runs: Arc<Mutex<Vec<JsonMap>>>,
}

impl Scene {
    /// An agent with a tool `delete` that needs a person.
    fn new(scripts: impl IntoIterator<Item = Script>) -> Self {
        let fake = scripts
            .into_iter()
            .fold(FakeClaude::default(), FakeClaude::then);
        let runs: Arc<Mutex<Vec<JsonMap>>> = Arc::default();
        let agent = fake.builder().tools(delete(&runs)).build().unwrap();
        let session = Session::new();
        Self {
            fake,
            agent,
            session,
            runs,
        }
    }

    /// The first run ends with a question about `a.txt`.
    async fn asked(next: impl IntoIterator<Item = Script>) -> (Self, Content) {
        let first = Script::new([vec![
            before("q-1", DELETE, &file("a.txt")),
            waits(DELETE, &file("a.txt")),
        ]]);
        let scene = Self::new([first].into_iter().chain(next));
        let answer = scene.run("Delete a.txt").await;
        assert_eq!(verdict(&scene.fake.answers()[0]), "defer");
        let question = answer.user_input_requests().next().unwrap().clone();
        (scene, question)
    }

    async fn run(&self, input: impl agent_framework_core::IntoMessages) -> AgentResponse {
        in_time(self.agent.run(input).session(&self.session))
            .await
            .unwrap()
    }

    fn runs(&self) -> usize {
        self.runs.lock().unwrap().len()
    }
}

fn delete(runs: &Arc<Mutex<Vec<JsonMap>>>) -> Tool {
    let runs = Arc::clone(runs);
    let run = move |arguments: &JsonMap| {
        runs.lock().unwrap().push(arguments.clone());
        "deleted".to_owned()
    };
    tool("delete", &["file"], run).needs_approval()
}

fn answered(question: &Content, approved: bool) -> Vec<Message> {
    vec![Message::new(
        Role::USER,
        vec![question.to_approval_response(approved).unwrap()],
    )]
}

/// The call comes again, runs and ends.
fn comes_again(input: &Value) -> Script {
    let mut messages = vec![before("q-2", DELETE, input), calls("q-3", "delete", input)];
    messages.extend(turn("Done.", "s-1"));
    Script::new([messages]).reruns()
}

#[tokio::test]
async fn a_call_waits_in_the_session_and_runs_after_a_yes() {
    let (scene, question) = Scene::asked([comes_again(&file("a.txt"))]).await;
    let request = question.as_approval_request().unwrap();
    let call = request.function_call.as_function_call().unwrap();
    assert_eq!((call.name.as_str(), call.hosted), ("delete", false));
    // The id of Claude Code can come again, so the request has its own.
    assert_eq!(call.call_id, "call-1");
    assert_ne!(request.id, "call-1");
    assert_eq!(
        Value::from(call.arguments.as_ref().unwrap().to_map()),
        file("a.txt")
    );
    assert_eq!(scene.runs(), 0);
    // The caller can keep the session as JSON in between.
    assert_eq!(
        scene.session.state().unwrap()[keys::APPROVALS]["pending_approval_requests"][0]["id"],
        request.id
    );

    let answer = scene.run(answered(&question, true)).await;
    assert_eq!(answer.text(), "Done.");
    assert_eq!(scene.runs(), 1);
    assert!(
        scene.fake.commands()[1]
            .arguments
            .contains(&"--resume=s-1".to_owned())
    );
    // The answer is no new message for Claude.
    assert_eq!(scene.fake.prompts(), ["Delete a.txt"]);
    let answers = scene.fake.answers();
    assert_eq!(verdict(&answers[1]), "allow");
    assert_eq!(result_text(&answers[2]), "deleted");
    assert!(!scene.session.contains(keys::APPROVALS));
}

#[tokio::test]
async fn a_no_reaches_claude_and_nothing_runs() {
    let (scene, question) = Scene::asked([comes_again(&file("a.txt"))]).await;
    scene.run(answered(&question, false)).await;
    let answers = scene.fake.answers();
    assert_eq!(verdict(&answers[1]), "deny");
    // Also when the program calls anyway.
    assert!(result_text(&answers[2]).contains("must allow"));
    assert_eq!(scene.runs(), 0);
}

#[tokio::test]
async fn a_yes_is_only_for_the_call_that_waited() {
    let (scene, question) = Scene::asked([comes_again(&file("b.txt"))]).await;
    scene.run(answered(&question, true)).await;
    assert_eq!(verdict(&scene.fake.answers()[1]), "defer");
    assert_eq!(scene.runs(), 0);
}

#[tokio::test]
async fn a_yes_counts_one_time() {
    let input = file("a.txt");
    let mut messages = vec![
        before("q-2", DELETE, &input),
        calls("q-3", "delete", &input),
    ];
    messages.extend([
        before("q-4", DELETE, &input),
        calls("q-5", "delete", &input),
        result("s-1", &json!({})),
    ]);
    let (scene, question) = Scene::asked([Script::new([messages]).reruns()]).await;
    scene.run(answered(&question, true)).await;
    assert_eq!(scene.runs(), 1);
    assert_eq!(verdict(&scene.fake.answers()[3]), "defer");

    let error = in_time(
        scene
            .agent
            .run(answered(&question, true))
            .session(&scene.session),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(scene.fake.commands().len(), 2);
}

#[tokio::test]
async fn an_answer_to_another_question_changes_nothing() {
    let (scene, question) = Scene::asked([comes_again(&file("a.txt"))]).await;
    let forged = Content::approval_response("call-1", true, None);
    let forged = vec![Message::new(Role::USER, vec![forged])];
    let error = in_time(scene.agent.run(forged.clone()).session(&scene.session))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    // Without the session nothing counts, also not the right id.
    let error = in_time(scene.agent.run(answered(&question, true)))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(scene.fake.commands().len(), 1);

    scene.run(answered(&question, true)).await;
    assert_eq!(scene.runs(), 1);
}

#[tokio::test]
async fn a_new_message_ends_the_call_that_waited() {
    let input = file("a.txt");
    // The call comes again. Then Claude tries another one, which cannot wait while the message waits.
    let first = vec![
        before("q-2", DELETE, &input),
        before("q-3", DELETE, &file("b.txt")),
        result("s-1", &json!({})),
    ];
    let script = Script::new([first, turn("Fine.", "s-1")]).reruns();
    let (scene, _) = Scene::asked([script]).await;
    let answer = scene.run("Leave it.").await;
    assert_eq!(answer.text(), "Fine.");
    assert_eq!(scene.fake.prompts(), ["Delete a.txt", "Leave it."]);
    let answers = scene.fake.answers();
    assert_eq!(verdict(&answers[1]), "deny");
    assert_eq!(verdict(&answers[2]), "nothing");
    assert!(!scene.session.contains(keys::APPROVALS));
}

/// The value of the run that waited is no value of the next one.
#[tokio::test]
async fn an_old_value_does_not_stay_in_the_next_answer() {
    let input = file("a.txt");
    let first = vec![
        before("q-2", DELETE, &input),
        result("s-1", &json!({ "structured_output": { "old": true } })),
    ];
    let script = Script::new([first, turn("Fine.", "s-1")]).reruns();
    let (scene, _) = Scene::asked([script]).await;
    let answer = scene.run("Leave it.").await;
    assert_eq!(answer.text(), "Fine.");
    assert_eq!(structured_output(&answer), None);
}

#[tokio::test]
async fn calls_side_by_side_are_asked_one_after_the_other() {
    // Claude Code does not lay a call aside that stands beside others, so it calls the tool.
    let input = file("a.txt");
    let messages = vec![
        before("q-1", DELETE, &input),
        calls("q-2", "delete", &input),
        before("q-3", DELETE, &input),
        waits(DELETE, &input),
    ];
    let scene = Scene::new([Script::new([messages])]);
    let answer = scene.run("Delete a.txt").await;
    let answers = scene.fake.answers();
    assert!(
        result_text(&answers[1]).contains("as the only call"),
        "{answers:?}"
    );
    assert_eq!(verdict(&answers[2]), "defer");
    assert_eq!(answer.user_input_requests().count(), 1);
    assert_eq!(scene.runs(), 0);
}

#[tokio::test]
async fn a_question_of_claude_code_becomes_an_approval() {
    let input = json!({ "command": "rm a.txt" });
    let first = vec![
        before("q-1", "Bash", &input),
        may("q-2", "Bash", &input),
        before("q-3", "Bash", &input),
        waits("Bash", &input),
    ];
    let mut second = vec![
        before("q-4", "Bash", &input),
        before("q-5", "Bash", &input),
        may("q-6", "Bash", &input),
    ];
    second.extend(turn("Done.", "s-1"));
    let scene = Scene::new([Script::new([first]), Script::new([second]).reruns()]);

    let answer = scene.run("Delete a.txt").await;
    let answers = scene.fake.answers();
    assert_eq!(verdict(&answers[0]), "nothing");
    assert_eq!(answers[1]["response"]["behavior"], "deny");
    assert_eq!(verdict(&answers[2]), "defer");
    let question = answer.user_input_requests().next().unwrap();
    let request = question.as_approval_request().unwrap();
    let call = request.function_call.as_function_call().unwrap();
    assert_eq!((call.name.as_str(), call.hosted), ("Bash", true));

    scene.run(answered(question, true)).await;
    let answers = scene.fake.answers();
    assert_eq!(verdict(&answers[3]), "allow");
    // The same command a second time is a new question.
    assert_eq!(verdict(&answers[4]), "nothing");
    assert_eq!(answers[5]["response"]["behavior"], "deny");
}

#[tokio::test]
async fn a_call_that_comes_before_the_hooks_has_its_answer_too() {
    let input = json!({ "command": "rm a.txt" });
    let first = vec![
        may("q-1", "Bash", &input),
        before("q-2", "Bash", &input),
        waits("Bash", &input),
    ];
    let mut second = vec![may("q-3", "Bash", &input), may("q-4", "Bash", &input)];
    second.extend(turn("Done.", "s-1"));
    let scene = Scene::new([Script::new([first]), Script::new([second]).reruns()]);
    let answer = scene.run("Delete a.txt").await;
    scene
        .run(answered(answer.user_input_requests().next().unwrap(), true))
        .await;
    let answers = scene.fake.answers();
    assert_eq!(
        answers[2]["response"],
        json!({ "behavior": "allow", "updatedInput": input })
    );
    assert_eq!(answers[3]["response"]["behavior"], "deny");
}

#[tokio::test]
async fn a_program_that_does_not_tell_about_the_call_gets_a_word_to_go_on() {
    let input = file("a.txt");
    let mut messages = vec![
        before("q-2", DELETE, &input),
        calls("q-3", "delete", &input),
    ];
    messages.extend(turn("Done.", "s-1"));
    let (scene, question) = Scene::asked([Script::new([messages])]).await;
    let answer = scene.run(answered(&question, true)).await;
    assert_eq!(answer.text(), "Done.");
    assert_eq!(scene.fake.prompts().len(), 2);
    assert_eq!(scene.runs(), 1);
}

#[tokio::test]
async fn without_a_session_nobody_is_asked() {
    let scene = Scene::new([Script::new([vec![
        calls("q-1", "delete", &file("a.txt")),
        result("s-1", &json!({})),
    ]])]);
    let answer = in_time(scene.agent.run("Delete a.txt")).await.unwrap();
    assert_eq!(answer.user_input_requests().count(), 0);
    assert_eq!(scene.runs(), 0);
    assert_eq!(scene.fake.requests("initialize")[0]["hooks"], Value::Null);
    let arguments = &scene.fake.commands()[0].arguments;
    assert!(
        !arguments
            .iter()
            .any(|argument| argument.starts_with("--permission-prompt-tool"))
    );
}

#[tokio::test]
async fn the_question_of_another_agent_stays_in_the_session() {
    let scene = Scene::new([Script::new([turn("Hello!", "s-1")])]);
    let call = Content::function_call("other", "pay", "{}");
    let other = serde_json::to_value(Content::approval_request("other", call)).unwrap();
    let record = json!({ "pending_approval_requests": [other], "rules": [] });
    scene.session.set(keys::APPROVALS, record.clone());
    scene.run("Hello").await;
    assert_eq!(scene.session.state().unwrap()[keys::APPROVALS], record);
}

#[tokio::test]
async fn a_program_with_a_callback_does_not_wait() {
    let messages = vec![
        before("q-1", DELETE, &file("a.txt")),
        calls("q-2", "delete", &file("a.txt")),
        result("s-1", &json!({})),
    ];
    let fake = FakeClaude::saying(messages);
    let runs = Arc::default();
    let agent = fake
        .builder()
        .options(ClaudeOptions {
            model: None,
            ..options()
        })
        .tools(delete(&runs));
    let agent = agent
        .on_function_approval(async |_| Ok(true))
        .build()
        .unwrap();
    in_time(agent.run("Delete a.txt").session(&Session::new()))
        .await
        .unwrap();
    assert_eq!(verdict(&fake.answers()[0]), "nothing");
    assert_eq!(runs.lock().unwrap().len(), 1);
}

/// Claude Code uses the id of a call again. The old answer was for the old call only.
#[tokio::test]
async fn an_answer_is_not_for_a_later_call_with_the_same_id() {
    // Also not when the later call has the same arguments.
    for name in ["b.txt", "a.txt"] {
        let next = Script::new([vec![
            before("q-4", DELETE, &file(name)),
            waits(DELETE, &file(name)),
        ]]);
        let scripts = [comes_again(&file("a.txt")), next, comes_again(&file(name))];
        let (scene, question) = Scene::asked(scripts).await;
        let yes = answered(&question, true);
        scene.run(yes.clone()).await;
        assert_eq!(scene.runs(), 1);
        let second = scene.run("Delete it").await;
        let second = second.user_input_requests().next().unwrap().clone();
        let error = in_time(scene.agent.run(yes).session(&scene.session)).await;
        assert_eq!(error.unwrap_err().kind(), ErrorKind::AgentInvalidRequest);
        assert_eq!(scene.runs(), 1);
        // The new question still waits.
        scene.run(answered(&second, true)).await;
        assert_eq!(scene.runs(), 2);
    }
}

/// Another call wants the same, for example the one of an agent that works for Claude.
#[tokio::test]
async fn an_answer_is_not_for_another_call_with_the_same_arguments() {
    let input = file("a.txt");
    let mut other = before("q-2", DELETE, &input);
    other["request"]["input"]["tool_use_id"] = "call-2".into();
    let mut messages = vec![
        other,
        calls_as("q-3", "call-2", &input),
        before("q-4", DELETE, &input),
        calls_as("q-5", "call-2", &input),
        calls_as("q-6", "call-1", &input),
        calls_as("q-7", "call-1", &input),
    ];
    messages.extend(turn("Done.", "s-1"));
    let (scene, question) = Scene::asked([Script::new([messages]).reruns()]).await;
    scene.run(answered(&question, true)).await;
    let answers = scene.fake.answers();
    assert_eq!(verdict(&answers[1]), "defer");
    assert!(result_text(&answers[2]).contains("must allow"));
    assert_eq!(verdict(&answers[3]), "allow");
    assert!(result_text(&answers[4]).contains("must allow"));
    assert_eq!(result_text(&answers[5]), "deleted");
    assert!(result_text(&answers[6]).contains("must allow"));
    assert_eq!(scene.runs(), 1);
}

fn calls_as(id: &str, call: &str, input: &Value) -> Value {
    let meta = json!({ "claudecode/toolUseId": call });
    let params = json!({ "name": "delete", "arguments": input, "_meta": meta });
    to_tools(id, "tools/call", &params)
}

#[tokio::test]
async fn an_answer_counts_one_time_after_a_restart() {
    let input = file("a.txt");
    let (scene, question) = Scene::asked([]).await;
    let saved = serde_json::to_string(&scene.session).unwrap();
    let yes = answered(&question, true);

    let mut scene = Scene::new([comes_again(&input)]);
    scene.session = serde_json::from_str(&saved).unwrap();
    scene.run(yes.clone()).await;
    assert_eq!(scene.runs(), 1);

    let saved = serde_json::to_string(&scene.session).unwrap();
    let mut scene = Scene::new([comes_again(&input)]);
    scene.session = serde_json::from_str(&saved).unwrap();
    let error = in_time(scene.agent.run(yes).session(&scene.session)).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(scene.runs(), 0);
}

#[tokio::test]
async fn answers_that_do_not_fit_change_nothing() {
    let (scene, question) = Scene::asked([comes_again(&file("a.txt"))]).await;
    let (yes, no) = (answered(&question, true), answered(&question, false));
    let refused = async |input: Vec<Message>| {
        let error = in_time(scene.agent.run(input).session(&scene.session)).await;
        assert_eq!(error.unwrap_err().kind(), ErrorKind::AgentInvalidRequest);
    };
    refused([yes.clone(), no].concat()).await;
    // The session goes on with another conversation, so this one does not wait there.
    scene.session.set_service_id(Some("s-2".into()));
    refused(yes.clone()).await;
    scene.session.set_service_id(Some("s-1".into()));
    assert_eq!(scene.fake.commands().len(), 1);
    // The same answer two times is one answer.
    scene.run([yes.clone(), yes].concat()).await;
    assert_eq!(scene.runs(), 1);
}

#[tokio::test]
async fn a_question_says_which_arguments_the_program_sets() {
    let input = file("a.txt");
    let mut scene = Scene::new([Script::new([vec![waits(DELETE, &input)]])]);
    let tool = delete(&scene.runs);
    let tool = tool.change(|spec| spec.forced_arguments = ["file".to_owned()].into());
    scene.agent = scene.fake.builder().tools(tool).build().unwrap();
    let answer = scene.run("Delete a.txt").await;
    let question = answer.user_input_requests().next().unwrap();
    assert!(question.forced_arguments().eq(["file"]));
}

/// A function of the program that asks a person must not show the value of the model as the one that goes out.
#[tokio::test]
async fn the_functions_of_the_program_hear_which_arguments_the_program_sets() {
    let messages = vec![
        may("q-1", DELETE, &file("a.txt")),
        may("q-2", "delete", &file("a.txt")),
        calls("q-3", "delete", &file("a.txt")),
        result("s-1", &json!({})),
    ];
    let fake = FakeClaude::saying(messages);
    let runs = Arc::default();
    let tool = delete(&runs).change(|spec| spec.forced_arguments = ["file".to_owned()].into());
    let agent = fake
        .builder()
        .tools(tool)
        .can_use_tool(async |question| {
            let is_ours = question.tool_name == DELETE;
            assert_eq!(question.forced_arguments.contains("file"), is_ours);
            let shown = if is_ours { SET_BY_THE_PROGRAM } else { "a.txt" };
            assert_eq!(question.shown_input()["file"], shown);
            assert_eq!(question.input["file"], "a.txt");
            Ok(PermissionAnswer::Allow { input: None })
        })
        .on_function_approval(async |question| {
            assert!(question.forced_arguments.iter().eq(["file"]));
            let shown = question.call.arguments.unwrap().to_map();
            assert_eq!(Value::from(shown), file(SET_BY_THE_PROGRAM));
            Ok(question.call.name == "delete")
        });
    in_time(agent.build().unwrap().run("Delete a.txt"))
        .await
        .unwrap();
    let answers = fake.answers();
    for answer in &answers[..2] {
        assert_eq!(answer["response"]["updatedInput"], file("a.txt"));
    }
    // The call that runs is the one of the model: the tool itself sets the value.
    assert_eq!(runs.lock().unwrap()[0]["file"], "a.txt");
}
