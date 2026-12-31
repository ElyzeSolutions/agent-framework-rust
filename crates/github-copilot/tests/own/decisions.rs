//! The answers of the functions of the caller.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::SET_BY_THE_PROGRAM;
use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk::hooks::{
    HookEvent, HookOutput, PreToolUseOutput, SessionHooks,
};
use agent_framework_github_copilot::copilot_sdk::rpc::{
    PermissionDecision, PermissionDecisionApproveForSession, PermissionDecisionApproveOnce,
    PermissionDecisionReject,
};
use agent_framework_testkit::{Logs, in_time};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::common::{FakeCopilot, asks, calls, idle, own_tool, shell};
use crate::{Runs, delete, file};

pub fn once() -> PermissionDecision {
    PermissionDecision::ApproveOnce(PermissionDecisionApproveOnce::default())
}

/// A hook that says yes to each tool.
pub struct Yes;

#[async_trait]
impl SessionHooks for Yes {
    async fn on_hook(&self, event: HookEvent) -> HookOutput {
        match event {
            HookEvent::PreToolUse { .. } => HookOutput::PreToolUse(PreToolUseOutput {
                permission_decision: Some("allow".to_owned()),
                ..PreToolUseOutput::default()
            }),
            _ => HookOutput::None,
        }
    }
}

async fn answer(request: &Value, options: CopilotOptions) -> Value {
    let fake = FakeCopilot::saying([asks("1", request), idle()]);
    let agent = fake.builder().options(options).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    fake.answer("1")
}

/// What Copilot gets when the function says "for the session" without a scope.
async fn for_session(request: Value) -> Value {
    let options = CopilotOptions::default().with_permissions(|_| {
        let decision = PermissionDecisionApproveForSession::default();
        std::future::ready(Ok(Some(PermissionDecision::ApproveForSession(decision))))
    });
    answer(&request, options).await
}

#[tokio::test]
async fn an_extension_gets_only_what_it_asked_for() {
    let launch = json!({
        "kind": "extension-launch",
        "canOfferSessionApproval": true,
        "extensionName": "docs",
        "environmentVariables": [],
    });
    let sent = for_session(launch).await;
    let expected = json!({ "kind": "extension-launch", "extensionName": "docs" });
    assert_eq!(sent["approval"], expected);

    let variables = json!({
        "kind": "extension-env-access",
        "canOfferSessionApproval": true,
        "extensionName": "docs",
        "environmentVariables": ["DOCS_KEY"],
    });
    let sent = for_session(variables).await;
    let expected = json!({
        "kind": "extension-env-access",
        "extensionName": "docs",
        "environmentVariables": ["DOCS_KEY"],
    });
    assert_eq!(sent["approval"], expected);
}

#[tokio::test]
async fn a_question_without_a_complete_scope_gets_one_yes() {
    let mut commands = shell("call-1", &["ls", "rm"]);
    // Without this name, the list would say less than the question.
    commands["commands"][1] = json!({ "readOnly": false });
    let unknown = json!({ "kind": "from-the-future", "target": "all" });
    let server = json!({ "kind": "mcp", "serverName": "docs", "readOnly": false });
    for request in [commands, unknown, server] {
        let logs = Logs::start();
        let sent = for_session(request).await;
        assert_eq!(sent, json!({ "kind": "approve-once" }));
        assert_eq!(logs.warnings().len(), 1);
    }
}

#[tokio::test]
async fn a_function_that_panics_does_not_allow_anything() {
    let options = CopilotOptions::default().with_permissions(|question| async move {
        assert_eq!(question.request_id.to_string(), "nothing", "a mistake");
        Ok(Some(once()))
    });
    let sent = answer(&shell("call-1", &["rm"]), options).await;
    assert_eq!(sent["kind"], "user-not-available");

    let runs = Runs::default();
    let fake = FakeCopilot::saying([calls("1", "delete", &file("a.txt")), idle()]);
    let agent = fake.builder().tools(delete(&runs));
    let agent = agent.on_function_approval(|call| async move {
        assert_eq!(call.call.name, "nothing", "a mistake");
        Ok(true)
    });
    in_time(agent.build().unwrap().run("Hi")).await.unwrap();
    assert_eq!(fake.answer("1")["error"], "approval_denied");
    assert_eq!(runs.lock().unwrap().len(), 0);
}

/// What the function for permissions says about the files, and the ids and the files that it heard of.
type Heard = Arc<Mutex<Vec<(String, String)>>>;

fn deciding(
    heard: &Heard,
    decide: impl Fn(&str) -> Option<PermissionDecision> + Send + Sync + 'static,
) -> CopilotOptions {
    let heard = Arc::clone(heard);
    CopilotOptions::default().with_permissions(move |question| {
        let request = question.request();
        assert_eq!(request["kind"], "custom-tool");
        assert_eq!(request["toolName"], "delete");
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let name = text(&request["args"]["file"]);
        let decision = decide(&name);
        let call = question.data.tool_call_id.clone();
        let call = call.unwrap_or_else(|| text(&request["toolCallId"]));
        heard.lock().unwrap().push((call, name));
        std::future::ready(Ok(decision))
    })
}

fn no() -> PermissionDecision {
    PermissionDecision::Reject(PermissionDecisionReject::default())
}

/// Copilot starts a call without a question, or not with the arguments of its question. The tool needs a yes for this call.
#[tokio::test]
async fn a_tool_that_needs_an_approval_never_runs_without_a_yes() {
    let heard = Heard::default();
    let options = deciding(&heard, |name| match name {
        "safe.txt" => Some(once()),
        "left.txt" => None,
        _ => Some(no()),
    });
    let ask = |id, call, name| asks(id, &own_tool(call, "delete", &file(name)));
    let fake = FakeCopilot::saying([
        calls("1", "delete", &file("a.txt")),
        ask("q-2", "call-2", "safe.txt"),
        calls("2", "delete", &file("b.txt")),
        ask("q-3", "call-3", "c.txt"),
        calls("3", "delete", &file("c.txt")),
        calls("4", "delete", &file("left.txt")),
        idle(),
    ]);
    let runs = Runs::default();
    let agent = fake.builder().options(options).tools(delete(&runs));
    let agent = agent.build().unwrap();
    in_time(agent.run("Hi").session(&Session::new()))
        .await
        .unwrap();
    for id in ["1", "2", "3", "4"] {
        assert_eq!(fake.answer(id)["error"], "approval_denied", "{id}");
    }
    assert_eq!(fake.answer("q-2")["kind"], "approve-once");
    assert_eq!(fake.answer("q-3")["kind"], "reject");
    assert_eq!(runs.lock().unwrap().len(), 0);
}

/// A yes to the question of Copilot is enough for the call, and it is for this call only. After an answer "for the session" Copilot asks
/// no more, so the tool asks.
#[tokio::test]
async fn a_yes_of_the_function_counts_for_one_call() {
    let heard = Heard::default();
    let options = deciding(&heard, |_| {
        let decision = PermissionDecisionApproveForSession::default();
        Some(PermissionDecision::ApproveForSession(decision))
    });
    let fake = FakeCopilot::saying([
        asks("q-1", &own_tool("call-1", "delete", &file("a.txt"))),
        calls("1", "delete", &file("a.txt")),
        calls("2", "delete", &file("a.txt")),
        idle(),
    ]);
    let runs = Runs::default();
    let agent = fake.builder().options(options).tools(delete(&runs));
    in_time(agent.build().unwrap().run("Hi")).await.unwrap();
    assert_eq!(fake.answer("q-1")["kind"], "approve-for-session");
    assert_eq!(runs.lock().unwrap().len(), 2);
    let heard = heard.lock().unwrap();
    let calls: Vec<_> = heard.iter().map(|(call, _)| call.as_str()).collect();
    assert_eq!(calls, ["call-1", "call-2"]);
}

/// A function of the program that asks a person must not show the value of the model as the one that goes out.
#[tokio::test]
async fn the_functions_of_the_program_hear_which_arguments_the_program_sets() {
    let runs = Runs::default();
    let tool = delete(&runs).change(|spec| spec.forced_arguments = ["file".to_owned()].into());
    // Copilot asks about the first call, and the tool about the second one. The third question is about a tool of a server of Copilot.
    let mut other = json!({ "kind": "mcp", "toolName": "delete", "serverName": "docs" });
    other["args"] = file("c.txt");
    let fake = FakeCopilot::saying([
        asks("q-1", &own_tool("call-1", "delete", &file("a.txt"))),
        calls("1", "delete", &file("a.txt")),
        calls("2", "delete", &file("b.txt")),
        asks("q-3", &other),
        idle(),
    ]);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&heard);
    let options = CopilotOptions::default().with_permissions(move |question| {
        let names = question
            .forced_arguments
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        let given = question.request()["args"]["file"].clone();
        let shown = question.shown_request()["args"]["file"].clone();
        seen.lock().unwrap().push((names, given, shown));
        std::future::ready(Ok(Some(once())))
    });
    let agent = fake.builder().options(options).tools(tool.clone());
    in_time(agent.build().unwrap().run("Hi")).await.unwrap();
    let ours = |name: &str| {
        (
            vec!["file".to_owned()],
            name.into(),
            SET_BY_THE_PROGRAM.into(),
        )
    };
    let expected = [
        ours("a.txt"),
        ours("b.txt"),
        (vec![], "c.txt".into(), "c.txt".into()),
    ];
    assert_eq!(*heard.lock().unwrap(), expected);
    // The call that runs is the one of the model: the tool itself sets the value.
    let files: Vec<_> = runs
        .lock()
        .unwrap()
        .iter()
        .map(|call| call["file"].clone())
        .collect();
    assert_eq!(files, ["a.txt", "b.txt"]);

    let fake = FakeCopilot::saying([calls("1", "delete", &file("a.txt")), idle()]);
    let agent = fake.builder().tools(tool).on_function_approval(|question| {
        let shown = question.call.arguments.unwrap().to_map();
        let is_right = question.forced_arguments.iter().eq(["file"])
            && Value::from(shown) == file(SET_BY_THE_PROGRAM);
        std::future::ready(Ok(is_right))
    });
    in_time(agent.build().unwrap().run("Hi")).await.unwrap();
    assert_eq!(runs.lock().unwrap().len(), 3);
}
