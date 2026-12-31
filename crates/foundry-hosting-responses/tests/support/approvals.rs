//! Agents that ask before they run a tool, and the answers of a caller.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ChatResponse, Content};
use agent_framework_core::{ChatOptions, ClientInfo, MiddlewareSet, Session, Tool, keys};
use agent_framework_harness::ToolApproval;
use agent_framework_testkit::{Act, ActingAgent, FakeClient, Reply as Said, answer, say, tool};
use serde_json::{Value, json};

use super::{Caller, Reply, agent, ask_in, call, content, map, stream};

/// The text of a request that asks about a tool: the id, the call and its arguments.
pub(crate) fn question_with(id: &str, call_id: &str, arguments: &Value) -> Content {
    content(json!({
        "type": "function_approval_request",
        "id": id,
        "function_call": {
            "type": "function_call", "call_id": call_id, "name": "delete_file", "arguments": arguments,
            "hosted": true, "server_name": "my_server", "additional_properties": {"server_label": "my_server"},
        },
    }))
}

pub(crate) fn question(id: &str) -> Content {
    question_with(id, "call_1", &json!("{\"path\": \"/foo\"}"))
}

/// Puts these questions into the session and says something else.
pub(crate) fn asks(in_session: Vec<Content>, act: Act) -> Act {
    Act::decide(move |request| {
        ask_in(request.session.as_ref().unwrap(), &in_session);
        act.clone()
    })
}

/// An agent that asks this in its first run.
pub(crate) fn asking(question: &Content) -> ActingAgent {
    let act = stream(vec![vec![question.clone()]]);
    agent(asks(vec![question.clone()], act))
}

/// Uses up all questions of the session and says these contents, one in each update.
pub(crate) fn after(contents: Vec<Content>) -> Act {
    let updates = contents.into_iter().map(|it| vec![it]).collect();
    asks(vec![], stream(updates))
}

/// The answer of a caller to a question.
pub(crate) fn decide(id: &str, approve: bool) -> Value {
    json!({"type": "mcp_approval_response", "approval_request_id": id, "approve": approve})
}

pub(crate) fn result(call_id: &str, output: &str) -> Value {
    json!({"type": "function_call_output", "call_id": call_id, "output": output})
}

/// Which name of a conversation the caller uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
    Answer,
    Talk,
}

pub(crate) const TALK: &str = "conv_22222222222222222222222222222222222222222222222222";

impl By {
    pub(crate) const ALL: [Self; 2] = [Self::Answer, Self::Talk];

    /// The fields of the first request.
    pub(crate) fn start(self) -> Value {
        match self {
            Self::Answer => json!({}),
            Self::Talk => json!({"conversation": TALK}),
        }
    }

    /// The fields of a request after this answer.
    pub(crate) fn next(self, reply: &Reply) -> Value {
        match self {
            Self::Answer => json!({"previous_response_id": reply.id()}),
            Self::Talk => self.start(),
        }
    }

    /// The name of the session after this answer.
    pub(crate) fn session(self, reply: &Reply) -> String {
        match self {
            Self::Answer => reply.id(),
            Self::Talk => TALK.to_owned(),
        }
    }
}

impl Caller {
    /// Sends these items with more fields of the request.
    pub(crate) async fn items(&self, items: Vec<Value>, is_stream: bool, more: Value) -> Reply {
        let mut body = map(json!({"input": items, "stream": is_stream}));
        body.extend(map(more));
        self.send(Value::Object(body)).await
    }

    /// Sends these items after an answer.
    pub(crate) async fn reply_to(
        &self,
        reply: &Reply,
        items: Vec<Value>,
        is_stream: bool,
    ) -> Reply {
        self.items(items, is_stream, By::Answer.next(reply)).await
    }
}

/// An agent with a model that calls a tool which needs a yes.
pub(crate) struct Guarded {
    pub(crate) agent: ChatAgent,
    pub(crate) client: FakeClient,
    ran: Arc<Mutex<Vec<String>>>,
}

fn guarded(
    first: ChatResponse,
    with_usage: bool,
    info: Option<ClientInfo>,
    more: Vec<Tool>,
    middleware: MiddlewareSet,
) -> Guarded {
    let replies = (1..8_u64).map(|count| {
        let first = first.clone();
        let is_service = info.is_some();
        Said::decide(move |_| {
            let mut now = if count == 1 {
                first.clone()
            } else {
                say("done")
            };
            if with_usage {
                let counts = json!({"input_token_count": 10 * count, "output_token_count": count});
                now.usage_details = Some(serde_json::from_value(counts).unwrap());
            }
            now.conversation_id = is_service.then(|| format!("resp_service_{count}"));
            now
        })
    });
    let client = FakeClient::new(replies);
    let client = match &info {
        Some(info) => client.with_info(info.clone()),
        None => client,
    };
    let ran = Arc::new(Mutex::new(Vec::new()));
    let runs = Arc::clone(&ran);
    let delete = tool("delete_file", &["path"], move |arguments| {
        let path = arguments["path"].as_str().unwrap();
        runs.lock().unwrap().push(path.to_owned());
        "deleted".to_owned()
    });
    let tools = std::iter::once(delete.needs_approval()).chain(more);
    let agent = ChatAgent::builder(client.clone())
        .tools(tools.collect::<Vec<_>>())
        .middleware(middleware);
    Guarded {
        agent: agent.build().unwrap(),
        client,
        ran,
    }
}

fn call_of(path: &str, index: usize) -> Content {
    let id = if index == 0 {
        "provider-call".to_owned()
    } else {
        format!("provider-call-{index}")
    };
    call(&id, "delete_file", json!({"path": path}))
}

fn calls_for(paths: &[&str]) -> ChatResponse {
    let paths = paths.iter().enumerate();
    answer(paths.map(|(index, path)| call_of(path, index)).collect())
}

impl Guarded {
    /// The model wants to delete these files. The calls are `provider-call`, `provider-call-1` and so on.
    pub(crate) fn new(paths: &[&str]) -> Self {
        guarded(calls_for(paths), false, None, vec![], MiddlewareSet::new())
    }

    /// The caller gets one question at a time.
    pub(crate) fn queued(paths: &[&str]) -> Self {
        let middleware = MiddlewareSet::new().with_agent(ToolApproval::new());
        guarded(calls_for(paths), false, None, vec![], middleware)
    }

    /// The model also counts tokens: 10 and 1 in its first answer, 20 and 2 in the second one.
    pub(crate) fn counting(paths: &[&str]) -> Self {
        guarded(calls_for(paths), true, None, vec![], MiddlewareSet::new())
    }

    /// The service of the model keeps the conversation.
    pub(crate) fn with_service(paths: &[&str]) -> Self {
        let info = ClientInfo {
            stores_by_default: true,
            ..ClientInfo::default()
        };
        guarded(
            calls_for(paths),
            false,
            Some(info),
            vec![],
            MiddlewareSet::new(),
        )
    }

    /// The model also calls a tool of the caller, two times: `host-a` and `host-b`. The guarded call is `approval-call`.
    pub(crate) fn mixed() -> Self {
        let first = answer(vec![
            call("approval-call", "delete_file", json!({"path": "/safe"})),
            call("host-a", "host_tool", json!({})),
            call("host-b", "host_tool", json!({})),
        ]);
        let schema = json!({"type": "object", "properties": {}});
        let host = Tool::declaration("host_tool", "Executed by the caller", schema);
        guarded(first, false, None, vec![host], MiddlewareSet::new())
    }

    /// Checks which files are deleted, and how often the model was asked.
    #[track_caller]
    pub(crate) fn assert_ran(&self, paths: &[&str], calls: usize) {
        assert_eq!(*self.ran.lock().unwrap(), paths);
        assert_eq!(self.client.calls(), calls);
    }

    /// The messages of the last request to the model, in their JSON form.
    pub(crate) fn last(&self) -> Vec<Value> {
        let request = self.client.requests().pop().unwrap();
        request.messages.visible().map(|it| json!(it)).collect()
    }

    /// True when a request to the model has this text somewhere.
    pub(crate) fn heard(&self, text: &str) -> bool {
        let requests = self.client.requests();
        let mut messages = requests.iter().flat_map(|it| it.messages.visible());
        messages.any(|it| json!(it).to_string().contains(text))
    }
}

/// The questions of a session in their JSON form, without the marks of the host.
pub(crate) fn pending(session: &Session) -> Vec<Value> {
    let record: Option<Value> = session.get(keys::APPROVALS).unwrap();
    let pending = record.and_then(|it| it["pending_approval_requests"].as_array().cloned());
    let clean = |mut question: Value| {
        if let Some(properties) = question["additional_properties"].as_object_mut() {
            properties.retain(|key, _| !key.starts_with("_foundry"));
        }
        json!(content(question))
    };
    pending.unwrap_or_default().into_iter().map(clean).collect()
}

/// The answers to questions that the agent got in this run: the id and the decision.
pub(crate) fn decisions(messages: &[Value]) -> Vec<(String, bool)> {
    let answers = super::contents_of(messages, "function_approval_response");
    let answers = answers.iter();
    answers
        .map(|it| {
            (
                it["id"].as_str().unwrap().to_owned(),
                it["approved"].as_bool().unwrap(),
            )
        })
        .collect()
}

/// The options of an agent whose service keeps answers, or not.
pub(crate) fn storing(is_on: bool) -> ChatOptions {
    super::models::storing_option(is_on)
}
