//! Whole runs: a stub agent, a real agent with a fake model, and their events as JSON.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, RunContext, RunInput};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponseUpdate, Error, Raw, Result,
};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, BoxFuture, ChatRequest, Emitter, IntoTools, RunRequest, Tool,
};
use agent_framework_testkit::{FakeClient, Reply, in_time};
use futures_util::StreamExt as _;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::approvals::at;
use super::flow::of_type;
use super::messages::as_json;
use super::values::{items, object};

/// `StubAgent`: gives the same updates in each run, and remembers what it got.
#[derive(Clone)]
pub struct Stub(Arc<StubParts>);

struct StubParts {
    info: AgentInfo,
    updates: Vec<AgentResponseUpdate>,
    requests: Mutex<Vec<RunRequest>>,
    /// Holds the updates back until it has a place.
    gate: Option<Semaphore>,
}

impl Stub {
    /// Without an update it says `response`.
    pub fn new(updates: &Value) -> Self {
        Self::build(updates, false)
    }

    /// Holds its updates back until [`Stub::open`].
    pub fn gated(updates: &Value) -> Self {
        Self::build(updates, true)
    }

    fn build(updates: &Value, is_gated: bool) -> Self {
        let mut updates: Vec<_> = items(updates).map(agent_update).collect();
        if updates.is_empty() {
            updates.push(agent_update(
                &json!({"contents": [{"type": "text", "text": "response"}], "role": "assistant"}),
            ));
        }
        Self(Arc::new(StubParts {
            info: AgentInfo {
                id: "stub-agent".into(),
                name: Some("stub-agent".into()),
                description: Some("stub agent".into()),
            },
            updates,
            requests: Mutex::default(),
            gate: is_gated.then(|| Semaphore::new(0)),
        }))
    }

    pub fn open(&self) {
        self.0.gate.as_ref().expect("a gate").add_permits(1);
    }

    pub fn requests(&self) -> Vec<RunRequest> {
        self.0.requests.lock().unwrap().clone()
    }

    /// `messages_received`
    pub fn messages(&self) -> Value {
        let requests = self.requests();
        requests
            .last()
            .map_or(json!([]), |request| as_json(&request.input))
    }

    /// The names of `tools_received`.
    pub fn tools(&self) -> Vec<String> {
        let request = self.requests().pop().expect("a request");
        let tools = request.options.tools.iter();
        tools.map(|tool| tool.name().to_owned()).collect()
    }
}

/// An update of an agent. With a `conversation_id` it has the update of the model service too.
pub fn agent_update(value: &Value) -> AgentResponseUpdate {
    let mut fields = object(value);
    let conversation = fields.remove("conversation_id");
    let mut update: AgentResponseUpdate =
        serde_json::from_value(fields.clone().into()).expect("an update");
    if let Some(id) = conversation {
        fields.insert("conversation_id".into(), id);
        update.raw = Raw::new(chat_update(&fields.into()));
    }
    update
}

pub fn chat_update(value: &Value) -> ChatResponseUpdate {
    serde_json::from_value(value.clone()).expect("an update")
}

impl Agent for Stub {
    fn info(&self) -> &AgentInfo {
        &self.0.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let parts = Arc::clone(&self.0);
        AgentStream::generate(|out| async move {
            parts.requests.lock().unwrap().push(request);
            if let Some(gate) = &parts.gate {
                gate.acquire().await.unwrap().forget();
            }
            for update in &parts.updates {
                out.send(update.clone()).await;
            }
            AgentResponse::from_updates(parts.updates.clone())
        })
    }
}

type Act = dyn Fn(RunRequest, Emitter<AgentResponseUpdate>) -> BoxFuture<'static, Result<()>>
    + Send
    + Sync;

/// An agent that does what a test says. Its answer is all that it sent.
pub struct Acting {
    info: AgentInfo,
    session_keys: Vec<String>,
    act: Arc<Act>,
}

impl Acting {
    pub fn new<F>(
        act: impl Fn(RunRequest, Emitter<AgentResponseUpdate>) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        Self {
            info: AgentInfo::default(),
            session_keys: Vec::new(),
            act: Arc::new(move |request, out| Box::pin(act(request, out))),
        }
    }

    /// An agent inside a workflow needs a name or an id.
    pub fn with_id(mut self, id: &str) -> Self {
        self.info.id = id.into();
        self
    }

    /// Declares keys of the session that belong to the model service.
    pub fn session_keys(mut self, keys: &[&str]) -> Self {
        self.session_keys = keys.iter().map(|key| (*key).to_owned()).collect();
        self
    }
}

impl Agent for Acting {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn session_keys(&self) -> Vec<String> {
        self.session_keys.clone()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let act = Arc::clone(&self.act);
        AgentStream::generate(|out| async move {
            act(request, out).await?;
            Ok(AgentResponse::default())
        })
    }
}

/// An answer of the model in one update for each list of contents.
pub fn reply(updates: &[Value]) -> Reply {
    let updates = updates.iter().map(|contents| match contents {
        Value::Array(_) => chat_update(&json!({"contents": contents, "role": "assistant"})),
        whole => chat_update(whole),
    });
    Reply::Updates(updates.collect())
}

/// The model says this.
pub fn says(text: &str) -> Reply {
    reply(&[json!([{"type": "text", "text": text}])])
}

pub fn call(name: &str, call_id: &str, arguments: impl Into<Value>) -> Value {
    json!({"type": "function_call", "name": name, "call_id": call_id, "arguments": arguments.into()})
}

/// The model wants this call.
pub fn calls(name: &str, call_id: &str, arguments: impl Into<Value>) -> Reply {
    reply(&[json!([call(name, call_id, arguments)])])
}

pub const NO_TOOLS: Option<Tool> = None;

/// A real agent with this model.
pub fn chat_agent(client: &FakeClient, tools: impl IntoTools) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).name("test_agent");
    let agent = agent.instructions("Test").tools(tools);
    agent.build().expect("an agent")
}

/// `AgentFrameworkAgent(agent=Agent(client=.., tools=..))`
pub fn screen(client: &FakeClient, tools: impl IntoTools) -> AgUiAgent {
    AgUiAgent::new(chat_agent(client, tools))
}

pub fn screen_with(client: &FakeClient, tools: impl IntoTools, options: AgUiOptions) -> AgUiAgent {
    AgUiAgent::with_options(chat_agent(client, tools), options)
}

/// `AgUiOptions` with a state of texts, `state_schema={name: {"type": kind}}`.
pub fn with_fields(fields: &[(&str, &str)]) -> AgUiOptions {
    let add = |options: AgUiOptions, (name, kind): &(&str, &str)| {
        options.state_field(*name, json!({"type": kind}))
    };
    fields.iter().fold(AgUiOptions::new(), add)
}

pub fn run_input(value: &Value) -> RunInput {
    serde_json::from_value(value.clone()).expect("the input of a run")
}

/// The ids of the thread and the run that most tests use.
pub fn in_run(thread: &str, run: &str, messages: &Value) -> Value {
    json!({"thread_id": thread, "run_id": run, "messages": messages})
}

/// The events of a run that must not fail.
pub async fn play(agent: &AgUiAgent, input: &Value) -> Value {
    play_as(agent, input, RunContext::new()).await
}

pub async fn play_as(agent: &AgUiAgent, input: &Value, context: RunContext) -> Value {
    let (events, error) = try_play(agent, input, context).await;
    assert!(error.is_none(), "the run failed: {error:?}\n{events}");
    events
}

/// The events of a run, and its error.
pub async fn try_play(
    agent: &AgUiAgent,
    input: &Value,
    context: RunContext,
) -> (Value, Option<Error>) {
    let mut stream = agent.run(run_input(input), context);
    in_time(async {
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            match event {
                Ok(event) => events.push(as_json(event)),
                Err(error) => return (events.into(), Some(error)),
            }
        }
        (events.into(), None)
    })
    .await
}

/// `{"messages": [{"role": "user", "content": text}]}`
pub fn user(text: &str) -> Value {
    json!({"messages": [{"role": "user", "content": text}]})
}

/// The same in a thread.
pub fn user_in(thread: &str, text: &str) -> Value {
    json!({"thread_id": thread, "messages": [{"role": "user", "content": text}]})
}

/// An answer to a question, without messages.
pub fn answer_in(thread: &str, question: &Value, payload: &Value) -> Value {
    let entry = json!({"interruptId": question, "status": "resolved", "payload": payload});
    json!({"thread_id": thread, "messages": [], "resume": [entry]})
}

/// The custom events with this name.
pub fn custom(events: &Value, name: &str) -> Value {
    let events = of_type(events, "CUSTOM");
    let events = items(&events).filter(|event| event["name"] == name);
    events.cloned().collect()
}

/// The id of the first question for a person.
pub fn question_id(events: &Value) -> Value {
    let questions = custom(events, "function_approval_request");
    let id = &items(&questions).next().expect("a question")["value"]["id"];
    assert!(id.is_string());
    id.clone()
}

/// Does this question of a thread wait? `tenant/thread` has a scope.
pub fn waits(agent: &AgUiAgent, thread: &str, id: &Value) -> bool {
    let id = id.as_str().expect("an id");
    agent.approvals().find_open(&at(thread), id).is_some()
}

/// The messages of the last request to the model.
pub fn model_messages(client: &FakeClient) -> Value {
    client.requests().last().map_or(json!([]), messages_of)
}

pub fn messages_of(request: &ChatRequest) -> Value {
    as_json(request.messages.visible().collect::<Vec<_>>())
}

/// All contents of these messages.
pub fn contents_in(messages: &Value) -> Value {
    let contents = items(messages).flat_map(|message| items(&message["contents"]));
    contents.cloned().collect()
}

/// `_clean_resolved_approvals_from_snapshot`: these messages in the snapshot of a run in which the agent gives these results.
pub async fn cleaned(messages: &Value, results: &[(&str, &str)]) -> Value {
    let result =
        |(call_id, result): &(&str, &str)| super::contents::function_result(*call_id, *result);
    let results: Value = results.iter().map(result).collect();
    let stub = Stub::new(&json!([
        {"contents": results, "role": "tool"},
        {"contents": [{"type": "text", "text": "Done."}], "role": "assistant"},
    ]));
    let mut input = messages.clone();
    super::values::push(&mut input, json!({"role": "user", "content": "Go on"}));
    let events = play(&AgUiAgent::new(stub), &json!({"messages": input})).await;
    super::stream::messages_in(&events)
}

/// The text of the message about this call.
pub fn text_of(messages: &Value, call_id: &str) -> Value {
    let message = items(messages).find(|message| message["toolCallId"] == call_id);
    message.expect("a message about the call")["content"].clone()
}

/// `[(message.role, message.text) for message in messages]` of the last request to the model.
pub fn roles_and_texts(client: &FakeClient) -> Value {
    let requests = client.requests();
    let messages = requests.last().expect("a request").messages.visible();
    messages
        .map(|message| json!([message.role.as_str(), message.text()]))
        .collect()
}
