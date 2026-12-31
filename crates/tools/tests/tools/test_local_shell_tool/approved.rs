//! The command is hidden from the model behind a reference, and a person approves it. Then the shell runs this command and no other.
//!
//! Python looks at the arguments of a replaced process. Here a real shell runs: each command writes its own word into one file, so the
//! file shows which commands ran and how often.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Role};
use agent_framework_core::{MiddlewareSet, RunRequest, Session};
use agent_framework_security::{Label, LabelTracker, PolicyEnforcer};
use agent_framework_testkit::{FakeClient, answer, play_agent};
use agent_framework_tools::shell::ShellFunction;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;

const SECURITY: &str = "__agent_framework_fides_security__";

/// An agent that asked a person about one hidden command.
struct Asked {
    agent: ChatAgent,
    tracker: Arc<LabelTracker>,
    session: Session,
    question: Content,
    /// The reference to the command.
    variable: String,
    folder: TempDir,
}

fn writes(folder: &TempDir, word: &str) -> String {
    let file = folder.path().join("ran");
    format!("printf '%s;' {word} >> '{}'", file.display())
}

fn hidden(tracker: &LabelTracker, session: &Session, command: &str) -> String {
    let variables = tracker.scope(Some(session)).variables();
    variables.store(command, &Label::untrusted()).unwrap()
}

fn arguments(command: &str) -> JsonMap {
    JsonMap::from_iter([("command".to_owned(), command.into())])
}

fn questions(answer: &AgentResponse) -> Vec<Content> {
    answer.user_input_requests().cloned().collect()
}

/// The arguments of the call that a question is about.
fn asked_for(question: &Content) -> Value {
    let request = question.as_approval_request().unwrap();
    let call = request.function_call.as_function_call().unwrap();
    serde_json::to_value(&call.arguments).unwrap()
}

impl Asked {
    async fn new(session: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let session = Session::with_id(session);
        let tracker = Arc::new(LabelTracker::new());
        let variable = hidden(&tracker, &session, &writes(&folder, "approved"));
        let reference = arguments(&format!("[{variable}]"));
        let mut call = Content::function_call("provider-shell-call", "run_shell", reference);
        call.as_function_call_mut().unwrap().id = Some("shell-call-occurrence".to_owned());
        let client = FakeClient::new([answer(vec![call])]);
        // The shell itself asks nobody, so the only question is the one of the policy about the hidden command.
        let shell = tool(LocalShellOptions {
            shell: Some("/bin/sh".into()),
            ..stateless()
        });
        let middleware = MiddlewareSet {
            tool: vec![
                Arc::clone(&tracker) as _,
                Arc::new(PolicyEnforcer::new().ask_person()),
            ],
            ..MiddlewareSet::default()
        };
        let agent = ChatAgent::builder(client).middleware(middleware);
        let agent = agent.tools(vec![shell.as_function(ShellFunction::default())]);
        let agent = agent.build().unwrap();
        let request = RunRequest {
            session: Some(session.clone()),
            ..RunRequest::new("Run the hidden command")
        };
        let played = play_agent(&agent, request, false).await;
        let [question] = <[_; 1]>::try_from(questions(played.response())).unwrap();
        let asked = Self {
            agent,
            tracker,
            session,
            question,
            variable,
            folder,
        };
        assert_eq!(asked.ran(), "");
        asked
    }

    fn yes(&self) -> Content {
        self.question.to_approval_response(true).unwrap()
    }

    async fn answer(&self, answer: Content, session: &Session) -> AgentResponse {
        let request = RunRequest {
            session: Some(session.clone()),
            ..RunRequest::new(vec![Message::new(Role::USER, vec![answer])])
        };
        let played = play_agent(&self.agent, request, false).await;
        played.response().clone()
    }

    /// The words of all commands that ran.
    fn ran(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("ran")).unwrap_or_default()
    }
}

#[tokio::test]
async fn test_variable_shell_approval_executes_only_the_reviewed_command() {
    let asked = Asked::new("exact-shell-approval").await;
    let request = asked.question.as_approval_request().unwrap();
    assert_eq!(request.id, "shell-call-occurrence");
    let call = request.function_call.as_function_call().unwrap();
    assert_eq!(call.call_id, "provider-shell-call");
    assert_eq!(call.name, "run_shell");
    let reference = json!({"command": format!("[{}]", asked.variable)});
    assert_eq!(asked_for(&asked.question), reference);

    asked.answer(asked.yes(), &asked.session).await;
    assert_eq!(asked.ran(), "approved;");
}

#[tokio::test]
async fn test_variable_shell_approval_blocks_changed_resolved_command() {
    let asked = Asked::new("changed-shell-variable").await;
    let mut state: Value = asked.session.get(SECURITY).unwrap().unwrap();
    let changed = json!(writes(&asked.folder, "changed")).to_string();
    state["variables"][&asked.variable]["content"] = changed.into();
    asked.session.set(SECURITY, state);

    let response = asked.answer(asked.yes(), &asked.session).await;
    assert_eq!(asked.ran(), "");
    let [second] = <[_; 1]>::try_from(questions(&response)).unwrap();
    let id = |question: &Content| question.as_approval_request().unwrap().id.clone();
    assert_ne!(id(&second), id(&asked.question));
    assert_eq!(asked_for(&second), asked_for(&asked.question));
}

#[tokio::test]
async fn test_variable_shell_approval_substitutions_cannot_change_executed_argv() {
    for change in ["reference", "command", "arguments", "request_id", "call_id"] {
        let asked = Asked::new(&format!("substituted-shell-{change}")).await;
        let mut yes = asked.yes();
        let response = yes.as_approval_response_mut().unwrap();
        let other = writes(&asked.folder, "other");
        let call = response.function_call.as_deref_mut().unwrap();
        let call = call.as_function_call_mut().unwrap();
        match change {
            "reference" => {
                let variable = hidden(&asked.tracker, &asked.session, &other);
                call.arguments = Some(arguments(&format!("[{variable}]")).into());
            }
            "command" => call.arguments = Some(arguments(&other).into()),
            "arguments" => {
                let mut more = arguments(&other);
                more.insert("unexpected".to_owned(), "substituted".into());
                call.arguments = Some(more.into());
            }
            "request_id" => response.id = "different-request".to_owned(),
            _ => call.call_id = "different-provider-call".to_owned(),
        }
        asked.answer(yes, &asked.session).await;
        let expected = if change == "request_id" {
            ""
        } else {
            "approved;"
        };
        assert_eq!(asked.ran(), expected, "{change}");
    }
}

#[tokio::test]
async fn test_variable_shell_approval_cannot_be_replayed_on_later_turn_or_session() {
    let asked = Asked::new("shell-approval-replay").await;
    let other = Session::with_id("different-shell-session");
    for session in [&asked.session, &asked.session, &other] {
        asked.answer(asked.yes(), session).await;
    }
    assert_eq!(asked.ran(), "approved;");
}
