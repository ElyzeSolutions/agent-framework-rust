//! What a host tells an agent reaches each part of it, also through agents around it.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, FilteredProvider, ProvidedAgent};
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{
    Agent, ContextProvider, HostNote, Middleware, MiddlewareFuture, MiddlewareSet, Next, Session,
    ToolCall,
};
use agent_framework_telemetry::LoggedAgent;
use agent_framework_testkit::{FakeClient, Reply};

type Heard = Arc<Mutex<Vec<String>>>;

struct Listener {
    id: &'static str,
    heard: Heard,
}

impl ContextProvider for Listener {
    fn id(&self) -> &str {
        self.id
    }

    fn note(&self, _: &Session, note: HostNote<'_>) -> Result<()> {
        let texts = |messages: &[&Message]| messages.iter().map(|one| one.text()).collect();
        let text: String = match note {
            HostNote::Added([]) => return Err(Error::new(ErrorKind::Other, "nothing")),
            HostNote::Kept(messages) | HostNote::Added(messages) => texts(messages),
            HostNote::Closed(ids) => ids.concat(),
            _ => String::new(),
        };
        let line = format!("{}: {text}", self.id);
        self.heard.lock().unwrap().push(line);
        Ok(())
    }
}

/// Middleware for tools that hears each no.
struct Policy(Heard);

impl Middleware<ToolCall> for Policy {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        next: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(async move { next.run(call).await })
    }

    fn on_rejected(&self, _: &Session, ids: &[&str]) {
        let line = format!("policy: {}", ids.concat());
        self.0.lock().unwrap().push(line);
    }
}

#[test]
fn a_note_reaches_all_parts_through_each_wrapper() {
    let heard = Heard::default();
    let listener = |id| Listener {
        id,
        heard: Arc::clone(&heard),
    };
    let agent = ChatAgent::builder(FakeClient::new::<Reply>([]))
        .provider(FilteredProvider::new(listener("inner")).unwrap())
        .middleware(MiddlewareSet::new().with_tool(Policy(Arc::clone(&heard))))
        .build()
        .unwrap();
    let agent = ProvidedAgent::new(Arc::new(agent), vec![Arc::new(listener("outer"))]).unwrap();
    let agent = LoggedAgent::new(agent);
    let session = Session::new();
    let (old, new) = (Message::user("old"), Message::user("new"));

    agent.note(&session, HostNote::Kept(&[&old])).unwrap();
    agent
        .note(&session, HostNote::Added(&[&old, &new]))
        .unwrap();
    agent
        .note(&session, HostNote::Closed(&["question"]))
        .unwrap();
    assert_eq!(
        *heard.lock().unwrap(),
        [
            "inner: old",
            "outer: old",
            "inner: oldnew",
            "outer: oldnew",
            "policy: question",
            "inner: question",
            "outer: question",
        ]
    );
    // A part that refuses stops the host.
    let error = agent.note(&session, HostNote::Added(&[])).unwrap_err();
    assert_eq!(error.message(), "nothing");
}
