//! An endpoint that keeps conversations, for an agent with security labels.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, Endpoint, MemorySnapshots, PredictState, RunContext, SnapshotStore,
    ThreadKey, ThreadSnapshot, session_id,
};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, FunctionCall, JsonMap, Role};
use agent_framework_core::{Agent, ChatRequest, Tool};
use agent_framework_security::SecureAgent;
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, say, tool};
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::{Request, StatusCode};
use serde_json::{Value, json};

pub const SCOPE: &str = "test";
/// The key of the state of [`SecureAgent`].
pub const SECURE: &str = "secure_agent";
/// What the state has for a conversation that is trusted and public.
pub const TRUSTED_PUBLIC: &str = r#"{"integrity": "trusted", "confidentiality": "public"}"#;

pub fn object(value: &Value) -> JsonMap {
    value.as_object().expect("an object").clone()
}

pub fn list(value: &Value) -> &[Value] {
    value.as_array().map_or_default(Vec::as_slice)
}

/// The names of the tools that ran.
#[derive(Clone, Default)]
pub struct Ran(Arc<Mutex<Vec<String>>>);

impl Ran {
    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// A tool that writes its name here.
    pub fn tool(&self, name: &str, arguments: &[&str], result: &'static str) -> Tool {
        let (log, name_in_log) = (Arc::clone(&self.0), name.to_owned());
        tool(name, arguments, move |_| {
            log.lock().unwrap().push(name_in_log.clone());
            result.to_owned()
        })
    }

    /// `protected_action`: it takes only public data, and nobody outside may lead to it.
    pub fn protected(&self) -> Tool {
        let policy =
            json!({"source_integrity": "trusted", "max_allowed_confidentiality": "public"});
        let tool = self.tool("protected_action", &[], "protected result");
        with_policy(tool, &policy)
    }
}

pub fn with_policy(tool: Tool, policy: &Value) -> Tool {
    let policy = object(policy);
    tool.change(move |spec| spec.additional_properties = policy)
}

pub fn wants(name: &str, call_id: &str) -> Content {
    FunctionCall::new(call_id, name, "{}").into()
}

/// The model wants these calls.
pub fn calls(calls: Vec<Content>) -> Reply {
    answer(calls).into()
}

pub fn has_result(request: &ChatRequest, call_id: &str) -> bool {
    let mut contents = request.messages.visible().flat_map(|it| &it.contents);
    contents.any(|it| {
        let result = it.as_function_result();
        result.is_some_and(|result| result.call_id == call_id)
    })
}

/// The model wants this tool, and it says `done` when it has the result.
pub fn uses(name: &'static str) -> Reply {
    Reply::decide(move |request| {
        if has_result(request, "own-call") {
            say("done").into()
        } else {
            calls(vec![wants(name, "own-call")])
        }
    })
}

/// A model that wants this tool in each turn.
pub fn always_uses(name: &'static str) -> FakeClient {
    FakeClient::new((0..8).map(|_| uses(name)))
}

/// An agent with all security.
pub fn secured(client: &FakeClient, tools: Vec<Tool>, secure: SecureAgent) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).tools(tools);
    agent.provider(secure).build().expect("an agent")
}

/// The options with a question about the steps of a plan.
pub fn with_steps() -> AgUiOptions {
    AgUiOptions::new()
        .state_field(
            "steps",
            json!({"type": "array", "items": {"type": "object"}}),
        )
        .predict(PredictState::new("steps", "draft_steps", "steps"))
}

/// One thread at an endpoint with a store.
pub struct Host {
    pub agent: AgUiAgent,
    endpoint: Endpoint,
    store: Arc<MemorySnapshots>,
    pub thread: String,
}

impl Host {
    pub fn new(agent: impl Agent + 'static, thread: &str) -> Self {
        Self::with(agent, AgUiOptions::new(), thread)
    }

    pub fn with(agent: impl Agent + 'static, options: AgUiOptions, thread: &str) -> Self {
        let store = Arc::new(MemorySnapshots::new());
        let options = options.shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
        let agent = AgUiAgent::with_options(agent, options);
        let endpoint = Endpoint::builder(agent.clone()).keepalive(None);
        let endpoint = endpoint.scope(|_| async { Ok(RunContext::scoped(SCOPE)) });
        Self {
            agent,
            endpoint: endpoint.build().expect("an endpoint"),
            store,
            thread: thread.to_owned(),
        }
    }

    /// The events of a request with these fields.
    pub async fn send(&self, fields: &Value) -> Value {
        let mut body = object(fields);
        body.insert("threadId".to_owned(), json!(self.thread));
        let request = Request::post("/").header("content-type", "application/json");
        let request = request.body(Bytes::from(json!(body).to_string())).unwrap();
        in_time(async {
            let answer = self.endpoint.handle(request).await;
            assert_eq!(answer.status(), StatusCode::OK);
            let parts: Vec<_> = answer.into_body().collect().await;
            let text = String::from_utf8(parts.concat()).unwrap();
            let events = text.lines().filter_map(|line| line.strip_prefix("data: "));
            events
                .map(|event| serde_json::from_str::<Value>(event).unwrap())
                .collect()
        })
        .await
    }

    /// The same for a request that must work.
    pub async fn ask(&self, fields: &Value) -> Value {
        let events = self.send(fields).await;
        assert_eq!(codes(&events), json!([]), "{events}");
        events
    }

    pub async fn say(&self, text: &str) -> Value {
        self.ask(&json!({"messages": [{"role": "user", "content": text}]}))
            .await
    }

    /// Answers questions, and says nothing else.
    pub async fn resume(&self, answers: &[Value]) -> Value {
        self.send(&json!({"messages": [], "resume": answers})).await
    }

    fn key(&self) -> ThreadKey {
        ThreadKey::new(SCOPE, self.thread.as_str()).expect("a key")
    }

    /// What the store has.
    pub async fn stored(&self) -> ThreadSnapshot {
        let stored = self.store.load(&self.key()).await.unwrap();
        stored.expect("a stored conversation")
    }

    pub async fn keep(&self, snapshot: ThreadSnapshot) {
        self.store.save(&self.key(), snapshot).await.unwrap();
    }

    /// Changes what the store has.
    pub async fn edit(&self, change: impl FnOnce(&mut ThreadSnapshot)) {
        let mut stored = self.stored().await;
        change(&mut stored);
        self.keep(stored).await;
    }

    /// Stores these messages, and this security state of their session.
    pub async fn keep_messages(&self, messages: &Value, secure: Option<Value>) {
        let state = secure.map(|mut state| {
            state["scope_id"] = json!(session_id(Some(SCOPE), &self.thread));
            object(&json!({SECURE: state}))
        });
        let snapshot = ThreadSnapshot {
            messages: list(messages).iter().map(object).collect(),
            session_state: state,
            ..ThreadSnapshot::default()
        };
        self.keep(snapshot).await;
    }

    /// The security state below this key.
    pub async fn security(&self, key: &str) -> Value {
        let state = self.stored().await.session_state.expect("a session");
        state.get(key).cloned().unwrap_or_default()
    }

    /// `(integrity, confidentiality)` of the conversation.
    pub async fn label_at(&self, key: &str) -> (String, String) {
        let state = self.security(key).await;
        let label = state["context_label"].as_str().expect("a label");
        let label: Value = serde_json::from_str(label).unwrap();
        let part = |name: &str| label[name].as_str().unwrap().to_owned();
        (part("integrity"), part("confidentiality"))
    }

    pub async fn is_open(&self) {
        let label = self.label_at(SECURE).await;
        assert_eq!(label, ("trusted".to_owned(), "public".to_owned()));
    }

    pub async fn is_tainted(&self) {
        let label = self.label_at(SECURE).await;
        assert_eq!(label, ("untrusted".to_owned(), "private".to_owned()));
    }

    /// The questions of the policy that wait.
    pub async fn waiting(&self) -> Vec<String> {
        let state = self.security(SECURE).await;
        let waiting = state["pending_policy_approvals"].as_object();
        let mut ids: Vec<String> = waiting
            .into_iter()
            .flatten()
            .map(|it| it.0.clone())
            .collect();
        ids.sort();
        ids
    }
}

pub fn of_type(events: &Value, name: &str) -> Vec<Value> {
    let events = list(events).iter().filter(|event| event["type"] == name);
    events.cloned().collect()
}

/// The codes of the errors.
pub fn codes(events: &Value) -> Value {
    let errors = of_type(events, "RUN_ERROR");
    errors.iter().map(|event| event["code"].clone()).collect()
}

/// `_run_finished_interrupts`
pub fn questions(events: &Value) -> Vec<Value> {
    let ends = of_type(events, "RUN_FINISHED");
    list(&ends.last().expect("an end")["outcome"]["interrupts"]).to_vec()
}

/// The results of the calls: `(id of the call, text)`.
pub fn results(events: &Value) -> Vec<(String, String)> {
    let part = |event: &Value, name: &str| event[name].as_str().unwrap().to_owned();
    let results = of_type(events, "TOOL_CALL_RESULT");
    let result = |event: &Value| (part(event, "toolCallId"), part(event, "content"));
    results.iter().map(result).collect()
}

/// `_is_policy_violation`
pub fn is_violation(events: &Value) -> bool {
    let results = results(events);
    results
        .iter()
        .any(|result| result.1.contains("Policy violation"))
}

pub fn decide(question: &Value, is_yes: bool) -> Value {
    json!({"interruptId": question, "status": "resolved", "payload": {"approved": is_yes}})
}

pub fn cancel(question: &Value) -> Value {
    json!({"interruptId": question, "status": "cancelled"})
}

/// A message in the store with one call.
pub fn stored_call(id: &str, call_id: &str, name: &str) -> Value {
    let function = json!({"name": name, "arguments": "{}"});
    let call = json!({"id": call_id, "type": "function", "function": function});
    json!({"id": id, "role": "assistant", "content": "", "toolCalls": [call]})
}

pub fn tool_message(id: &str, call_id: &str, content: impl Into<Value>) -> Value {
    json!({"id": id, "role": "tool", "toolCallId": call_id, "content": content.into()})
}

/// No message for the model tells where it comes from.
pub fn check_no_marks(client: &FakeClient) {
    for request in client.requests() {
        for message in request.messages.visible() {
            let is_mark = |name: &String| name.contains("origin");
            assert!(!message.additional_properties.keys().any(is_mark));
        }
    }
}

/// The text of the last message of a person.
pub fn asked(request: &ChatRequest) -> (usize, String) {
    let messages: Vec<_> = request.messages.visible().collect();
    let place = messages.iter().rposition(|it| it.role == Role::USER);
    let place = place.expect("a person says something");
    (place, messages[place].text())
}
