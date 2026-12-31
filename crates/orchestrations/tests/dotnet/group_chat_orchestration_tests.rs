//! `GroupChatOrchestrationTests.cs`

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::Tool;
use agent_framework_core::types::{AgentResponse, Content, FunctionCall, FunctionResult};
use agent_framework_orchestrations::{GroupChatBuilder, RoundRobinManager};
use agent_framework_testkit::{FakeClient, answer, say, tool};
use agent_framework_workflows::{
    CheckpointStorage as _, InMemoryCheckpointStorage, RequestInfo, WorkflowEvent, WorkflowRun,
};
use serde_json::json;

use crate::common::{done, streamed};

/// Runs until there is nothing to do, and gives the events.
async fn events(run: WorkflowRun, is_streamed: bool) -> Vec<WorkflowEvent> {
    if is_streamed {
        streamed(run).await
    } else {
        done(run).await.events().to_vec()
    }
}

fn question(events: &[WorkflowEvent]) -> RequestInfo {
    let mut events = events.iter();
    let found = events.find_map(|event| match event {
        WorkflowEvent::Request(request) => Some(request.clone()),
        _ => None,
    });
    found.unwrap()
}

/// Two agents. The first one calls this tool at its first turn.
struct Chat {
    builder: GroupChatBuilder,
    clients: [FakeClient; 2],
    storage: Arc<InMemoryCheckpointStorage>,
}

fn chat(call: Content, tools: &[Tool]) -> Chat {
    let first = FakeClient::new([answer(vec![call]), say("agent1 final response")]);
    let second = FakeClient::new([say("agent2 reply")]);
    let one = ChatAgent::builder(first.clone()).name("agent1");
    let one = one.tools(tools.to_vec());
    let two = ChatAgent::builder(second.clone()).name("agent2").build();
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let shared: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
    let agents = [Arc::new(one.build().unwrap()), Arc::new(two.unwrap())];
    Chat {
        builder: GroupChatBuilder::new(agents)
            .manager(RoundRobinManager::new)
            .max_rounds(2)
            .checkpoints(shared)
            .intermediate_from_all(),
        clients: [first, second],
        storage,
    }
}

impl Chat {
    /// Runs until the question. Then another process loads the last checkpoint, gives the answer and runs to the end.
    async fn asks_and_goes_on(
        &self,
        is_streamed: bool,
        reply: impl Fn(Content) -> Content,
    ) -> Vec<WorkflowEvent> {
        let run = self.builder.build().unwrap().run("hello".to_owned());
        let asked = question(&events(run, is_streamed).await);
        assert_eq!(self.clients.each_ref().map(FakeClient::calls), [1, 0]);
        let saved = self.storage.latest("GroupChat").await.unwrap().unwrap();

        let run = self.builder.build().unwrap().resume();
        let run = run.checkpoint(saved.checkpoint_id);
        let content = asked.data.get::<Content>().unwrap();
        let events = events(run.answer(&asked.request_id, reply(content)), is_streamed).await;
        assert_eq!(self.clients.each_ref().map(FakeClient::calls), [2, 1]);
        events
    }

    /// The second agent hears the answer of the first one, but nothing about its tools.
    fn assert_second_hears_only_text(&self) {
        let request = &self.clients[1].requests()[0];
        let messages = request.messages.visible();
        let contents: Vec<_> = messages.flat_map(|one| &one.contents).collect();
        let texts: Vec<_> = contents.iter().filter_map(|one| one.as_text()).collect();
        assert_eq!(texts, ["hello", "agent1 final response"]);
        assert_eq!(contents.len(), 2);
    }
}

fn guarded(name: &str) -> Tool {
    tool(name, &["value"], |_| "tool result".to_owned()).needs_approval()
}

/// The question comes again after a restart, and the tool runs one time.
#[tokio::test]
async fn group_chat_tool_approval_json_checkpoint_resume_preserves_function_call_content_and_invokes_tool_async()
 {
    let weather = guarded("GetWeather");
    let call = Content::function_call("call-1", "GetWeather", r#"{"value": "Amsterdam"}"#);
    let chat = chat(call, std::slice::from_ref(&weather));
    let run = chat.builder.build().unwrap().run("the weather?".to_owned());
    question(&events(run, false).await);
    let saved = chat.storage.latest("GroupChat").await.unwrap().unwrap();

    let workflow = chat.builder.build().unwrap();
    let run = workflow.resume().checkpoint(saved.checkpoint_id);
    let asked = question(&events(run, false).await);
    let content = asked.data.get::<Content>().unwrap();
    let request = content.as_approval_request().unwrap();
    let call = request.function_call.as_function_call().unwrap();
    assert_eq!((&*call.name, weather.call_count()), ("GetWeather", 0));

    let yes = content.to_approval_response(true).unwrap();
    let run = workflow.resume().answer(&asked.request_id, yes);
    events(run, false).await;
    assert_eq!(weather.call_count(), 1);
}

#[tokio::test]
async fn group_chat_tool_approval_response_conversation_continues_async() {
    for (approved, is_streamed, substitute) in (0..8).map(|n| (n & 1 > 0, n & 2 > 0, n & 4 > 0)) {
        let privileged = guarded("DoSomethingPrivileged");
        let other = tool("SubstitutedTool", &["value"], |_| "bad".to_owned());
        let json = r#"{"value": "trusted"}"#;
        let call = Content::function_call("approve_call_1", "DoSomethingPrivileged", json);
        let chat = chat(call, &[privileged.clone(), other.clone()]);
        chat.asks_and_goes_on(is_streamed, |question| {
            if !substitute {
                return question.to_approval_response(approved).unwrap();
            }
            // Somebody changes the call between the question and the answer. As in Python, it approves nothing. .NET runs the call
            // of the question.
            let id = &question.as_approval_request().unwrap().id;
            let call = FunctionCall::new("other", "SubstitutedTool", r#"{"value": "untrusted"}"#);
            Content::approval_response(id, approved, Some(call.into()))
        })
        .await;
        let case = (approved, is_streamed, substitute);
        assert_eq!(
            privileged.call_count(),
            u32::from(approved && !substitute),
            "{case:?}"
        );
        assert_eq!(other.call_count(), 0);
        chat.assert_second_hears_only_text();
    }
}

#[tokio::test]
async fn group_chat_function_call_externally_resolved_conversation_continues_async() {
    let schema = json!({"type": "object", "properties": {}});
    let external = Tool::declaration("FetchExternalData", "Fetches external data", schema);
    let call = Content::function_call("fcc_call_1", "FetchExternalData", "{}");
    let chat = chat(call, &[external]);
    let events = chat.asks_and_goes_on(false, |question| {
        let call = question.as_function_call().unwrap();
        let data = vec!["external-data-payload".into()];
        FunctionResult::new(&call.call_id, data).into()
    });
    let events = events.await;
    let progress = events.iter().filter_map(|event| match event {
        WorkflowEvent::Intermediate { executor_id, data } => {
            Some((&**executor_id, data.get::<AgentResponse>()?.text()))
        }
        _ => None,
    });
    let expected = [
        ("agent1", "agent1 final response".to_owned()),
        ("agent2", "agent2 reply".to_owned()),
    ];
    assert_eq!(progress.collect::<Vec<_>>(), expected);
    chat.assert_second_hears_only_text();
}
