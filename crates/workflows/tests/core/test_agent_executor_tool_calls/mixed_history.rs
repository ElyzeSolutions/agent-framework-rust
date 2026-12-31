//! A call for a computer and a local function in one answer, with the histories of the real agent.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::{ChatAgent, FileHistory, SessionHistory};
use agent_framework_core::types::{ChatResponse, Content, FunctionCall, Message};
use agent_framework_core::{
    Agent as _, ChatOptions, Delivery, History, HistoryStore as _, RunRequest, Session,
};
use agent_framework_testkit::{FakeClient, answer, say, tool};
use agent_framework_workflows::{
    CheckpointStorage as _, InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
    WorkflowCheckpoint, WorkflowEvent,
};
use serde_json::{Value, json};

use super::{events, last_request, questions};
use crate::helpers::{TempFolder, done, shared};

const NAME: &str = "MixedAgent";

/// Where the conversation is kept.
#[derive(Clone, Copy)]
enum Keeper<'a> {
    /// The usual history in the session.
    Session,
    /// A history in the session that the caller chose.
    Named,
    Service,
    Files(&'a TempFolder),
}

/// One agent whose model wants both tools at the same time.
struct Case<'a> {
    client: FakeClient,
    runs: Arc<AtomicUsize>,
    keeper: Keeper<'a>,
    function_first: bool,
}

impl<'a> Case<'a> {
    fn new(keeper: Keeper<'a>, function_first: bool) -> Self {
        let mut function = FunctionCall::new("function-call-1", "local_compute", "{}");
        function.id = Some("function-item-1".to_owned());
        let screenshot = vec![json!({"type": "screenshot"})];
        let computer = Content::computer_call("computer-item-1", "computer-call-1", screenshot);
        let mut calls = vec![function.into(), computer.unwrap()];
        if !function_first {
            calls.reverse();
        }
        let id = matches!(keeper, Keeper::Service).then(|| "conversation-1".to_owned());
        let texts = ["Mixed batch complete.", "Mixed batch complete."];
        let mut replies = vec![answer(calls)];
        replies.extend(texts.map(say));
        let replies = replies.into_iter().map(|reply| ChatResponse {
            conversation_id: id.clone(),
            ..reply
        });
        Self {
            client: FakeClient::new(replies),
            runs: Arc::default(),
            keeper,
            function_first,
        }
    }

    fn agent(&self) -> ChatAgent {
        let runs = Arc::clone(&self.runs);
        let compute = tool("local_compute", &[], move |_| {
            runs.fetch_add(1, Ordering::SeqCst);
            "local result".to_owned()
        });
        let build = ChatAgent::builder(self.client.clone())
            .name(NAME)
            .tools(compute);
        let build = match self.keeper {
            Keeper::Session => build,
            Keeper::Named => {
                build.provider(History::new(SessionHistory::with_id("workflow_history")))
            }
            Keeper::Service => build.options(&ChatOptions {
                store: Some(true),
                ..ChatOptions::default()
            }),
            Keeper::Files(folder) => {
                build.provider(History::new(FileHistory::new(&folder.0).unwrap()))
            }
        };
        build.build().unwrap()
    }

    fn workflow(&self, storage: &Arc<InMemoryCheckpointStorage>) -> Workflow {
        let build = WorkflowBuilder::new(&Arc::new(self.agent())).name("mixed");
        build.checkpoints(shared(storage)).build().unwrap()
    }

    fn expected(&self) -> [&str; 2] {
        if self.function_first {
            ["function-call-1", "computer-call-1"]
        } else {
            ["computer-call-1", "function-call-1"]
        }
    }

    /// The `call_id` of each result that the model got in its last request.
    fn results(&self) -> Vec<String> {
        let parts = last_request(&self.client).into_iter();
        let ids = parts.filter_map(|(_, content)| {
            let function = content.as_function_result().map(|one| one.call_id.clone());
            function.or_else(|| content.as_computer_result().map(|one| one.call_id.clone()))
        });
        ids.collect()
    }

    /// Runs until the pause, looks at the state, and goes on. Gives the workflow that went on.
    async fn check(
        &self,
        is_streamed: bool,
        restores: bool,
        paused: impl AsyncFnOnce(&WorkflowCheckpoint),
    ) -> Workflow {
        let storage = Arc::new(InMemoryCheckpointStorage::new());
        let mut workflow = self.workflow(&storage);
        let run = workflow.run("Use both".to_owned());
        let asked = questions(&events(run, is_streamed).await);
        assert_eq!(asked.len(), 1);
        assert!(asked[0].1.as_computer_call().is_some());
        assert_eq!(self.client.calls(), 1);
        assert_eq!(self.runs.load(Ordering::SeqCst), 1);

        let last = storage.latest("mixed").await.unwrap().unwrap();
        let waiting = &saved(&last)["pending_responses_to_agent"];
        assert_eq!(waiting.as_array().unwrap().len(), 1);
        assert_eq!(waiting[0]["type"], "function_result");
        assert_eq!(waiting[0]["call_id"], "function-call-1");
        paused(&last).await;

        if restores {
            workflow = self.workflow(&storage);
        }
        let mut run = workflow.resume();
        if restores {
            run = run.checkpoint(last.checkpoint_id);
        }
        let screen = Content::data("png", "image/png");
        let screen = Content::computer_result("computer-call-1", Some(screen)).unwrap();
        let run = run.answer(asked[0].0.request_id.clone(), screen);
        let events = events(run, is_streamed).await;
        assert!(events.iter().any(|event| event.name() == "output"));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, WorkflowEvent::Failed { .. }))
        );
        assert_eq!(self.client.calls(), 2);
        assert_eq!(self.runs.load(Ordering::SeqCst), 1);
        assert_eq!(self.results(), self.expected());
        workflow
    }
}

/// What the executor of the agent saved.
fn saved(checkpoint: &WorkflowCheckpoint) -> &Value {
    &checkpoint.state["_executor_state"][NAME]
}

fn has_function_result(messages: &[Message]) -> bool {
    let mut contents = messages.iter().flat_map(|message| &message.contents);
    contents.any(|content| content.as_function_result().is_some())
}

/// All pairs of two switches.
const WAYS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

#[tokio::test]
async fn test_workflow_mixed_computer_and_local_function_pauses_and_resumes_in_call_order() {
    for keeper in [Keeper::Session, Keeper::Named, Keeper::Service] {
        for function_first in [false, true] {
            for (is_streamed, restores) in WAYS {
                let case = Case::new(keeper, function_first);
                case.check(is_streamed, restores, async |_| ()).await;
            }
        }
    }
}

#[tokio::test]
async fn test_workflow_mixed_computer_and_local_function_file_history() {
    for function_first in [false, true] {
        for (is_streamed, restores) in WAYS {
            let folder = TempFolder::new();
            let case = Case::new(Keeper::Files(&folder), function_first);
            let paused = async |last: &WorkflowCheckpoint| {
                let id = saved(last)["agent_session"]["session_id"].as_str().unwrap();
                let history = FileHistory::new(&folder.0).unwrap();
                let messages = history.load(&Session::with_id(id)).await.unwrap();
                assert_eq!(messages.len(), 2);
                assert!(!has_function_result(&messages));
            };
            let workflow = case.check(is_streamed, restores, paused).await;
            done(workflow.run("Start a new task".to_owned())).await;
            assert_eq!(case.results(), case.expected());
            assert_eq!(case.runs.load(Ordering::SeqCst), 1);
        }
    }
}

#[tokio::test]
async fn test_direct_agent_mixed_computer_turn_keeps_function_result_in_file_history() {
    let folder = TempFolder::new();
    let case = Case::new(Keeper::Files(&folder), false);
    let session = Session::new();
    let mut request = RunRequest::new(vec![Message::user("Use both")]);
    request.session = Some(session.clone());
    request.delivery = Delivery::Whole;
    let response = case.agent().respond(request).finish().await.unwrap();
    assert_eq!(response.user_input_requests().count(), 1);
    let history = FileHistory::new(&folder.0).unwrap();
    assert!(has_function_result(&history.load(&session).await.unwrap()));
}
