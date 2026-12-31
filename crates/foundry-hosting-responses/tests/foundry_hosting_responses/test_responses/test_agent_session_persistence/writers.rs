//! Two requests that write the same conversation.

use std::sync::Arc;

use agent_framework_agent::SessionStore;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{AgentSetup, Session};
use agent_framework_foundry_hosting::{
    FoundrySessions, LocalStateStores, RequestContext, SessionStores, session_key,
};
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesHost};
use agent_framework_testkit::{Act, ActingAgent, text_updates};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::support::sessions::{Sessions, until};
use crate::support::{Caller, Reply, agent, ask, host, host_of, read, source};

const TALK: &str = "conv_0123456789abcdef00writr0writr0writr0writr0writr012";
const PARENT: &str = "caresp_0123456789abcdef00writr0writr0writr0writr0writr012";
const THREAD: &str = "private-service-thread";
const BUSY: &str = "in-flight turn";

fn in_talk() -> Value {
    json!({"conversation": TALK})
}

/// An agent whose service keeps the conversation. The first run waits for a permit.
fn service(gate: &Arc<Semaphore>) -> ActingAgent {
    let gate = Arc::clone(gate);
    let act = Act::decide(move |request| {
        let session = request.session.as_ref().unwrap();
        session.set_service_id(Some(json!(THREAD)));
        let words = Act::Stream(text_updates("m", &["turn"]));
        Act::Gate(vec![], Arc::clone(&gate), Box::new(words))
    });
    ActingAgent::new(act).with_setup(AgentSetup {
        service_stores: true,
        ..AgentSetup::default()
    })
}

/// Servers that share a folder with their sessions.
struct Replicas {
    _folder: tempfile::TempDir,
    states: LocalStateStores,
}

impl Replicas {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let states = LocalStateStores::new(folder.path());
        Self {
            _folder: folder,
            states,
        }
    }

    fn sessions(&self) -> Arc<dyn SessionStores> {
        Arc::new(FoundrySessions::new(Arc::new(self.states.clone())))
    }

    /// The sessions as one request sees them.
    fn store(&self) -> Arc<dyn SessionStore> {
        let sessions = self.sessions();
        sessions.for_request(None, &RequestContext::default())
    }

    /// One more server.
    fn caller(&self, agent: &ActingAgent, history: HistorySource) -> Caller {
        let host = host_of(source(agent)).history(history);
        Caller::local(host.sessions(self.sessions()))
    }

    async fn put(&self, id: &str, service: Option<Value>) {
        let session = Session::new();
        session.set_service_id(service);
        let key = session_key(None, id).unwrap();
        self.store().save(&key, &session).await.unwrap();
    }

    async fn get(&self, id: &str) -> Session {
        let key = session_key(None, id).unwrap();
        self.store().load(&key).await.unwrap().unwrap()
    }
}

/// Sends the same request to both servers at once.
async fn both(callers: [Caller; 2], more: Value) -> [Reply; 2] {
    let [first, second] = callers;
    let (first, second) = tokio::join!(
        first.say_with("hello", false, more.clone()),
        second.say_with("hello", false, more),
    );
    [first, second]
}

#[tokio::test]
async fn test_service_conversation_claim_prevents_parallel_provider_dispatch() {
    for has_head in [false, true] {
        let replicas = Replicas::new();
        if has_head {
            replicas.put(TALK, Some(json!(THREAD))).await;
        }
        let gate = Arc::new(Semaphore::new(0));
        let agent = service(&gate);
        let caller = || replicas.caller(&agent, HistorySource::InferenceService);
        let first = tokio::spawn({
            let caller = caller();
            async move { caller.say_with("hello", false, in_talk()).await }
        });
        agent.until_open(1).await;
        // Another server sees the claim.
        let blocked = caller().say_with("hello", false, in_talk()).await;
        blocked.assert_wrong(BUSY);
        assert_eq!(agent.requests().len(), 1);
        gate.add_permits(2);
        first.await.unwrap().complete();
        assert!(
            !replicas
                .get(TALK)
                .await
                .contains("_foundry_conversation_claim")
        );
        let next = caller().say_with("hello", false, in_talk()).await;
        next.complete();
        assert_eq!(agent.requests().len(), 2);
    }
}

#[tokio::test]
async fn test_concurrent_continuations_of_one_session_follow_conditional_write_contract() {
    let cases = [
        (HistorySource::InferenceService, false),
        (HistorySource::Agent, false),
        (HistorySource::Host, false),
        (HistorySource::Host, true),
    ];
    for (history, is_talk) in cases {
        let replicas = Replicas::new();
        let is_host = history == HistorySource::Host;
        let id = if is_talk { TALK } else { PARENT };
        replicas.put(id, (!is_host).then(|| json!(THREAD))).await;
        // The two runs meet, so both have read the session before one writes its end.
        let gate = Arc::new(Semaphore::new(0));
        let agent = if is_host {
            let words = Act::Stream(text_updates("m", &["ok"]));
            agent(Act::Gate(vec![], Arc::clone(&gate), Box::new(words)))
        } else {
            service(&gate)
        };
        let more = if is_talk {
            in_talk()
        } else {
            json!({"previous_response_id": PARENT})
        };
        let callers = [(); 2].map(|()| replicas.caller(&agent, history));
        let expected = if is_host { 2 } else { 1 };
        let release = async {
            until(|| agent.requests().len() == expected).await;
            gate.add_permits(2);
        };
        let (replies, ()) = tokio::join!(both(callers, more), release);
        let is_done = |reply: &&Reply| reply.answer()["status"] == "completed";
        let done = replies.iter().filter(is_done).count();
        assert_eq!(agent.requests().len(), expected);
        if is_host && !is_talk {
            assert_eq!(done, 2);
            continue;
        }
        assert_eq!(done, 1);
        let lost = replies.iter().find(|reply| !is_done(reply)).unwrap();
        let (code, text) = lost.failure();
        // The other server read the session before the claim or after it.
        let is_late = code == "invalid_prompt" && text.contains("cannot be forked");
        assert!(code == "conversation_locked" || is_late, "{code}: {text}");
    }
}

/// A host whose sessions cannot be saved with this error. Its agent keeps the conversation at a service.
fn failing(act: Act) -> (Caller, Sessions, ActingAgent) {
    let agent = ActingAgent::new(act).with_setup(AgentSetup {
        service_stores: true,
        ..AgentSetup::default()
    });
    let sessions = Sessions::default();
    let host: ResponsesHost = host_of(source(&agent)).history(HistorySource::InferenceService);
    let caller = Caller::local(host.sessions(Arc::new(sessions.clone())));
    (caller, sessions, agent)
}

#[tokio::test]
async fn test_failed_service_conversation_dispatch_keeps_claim() {
    let error = Error::new(ErrorKind::ChatClient, "provider timed out");
    let (caller, sessions, agent) = failing(Act::Break(vec![], error));
    let failed = caller.say_with("hello", false, in_talk()).await;
    failed.assert_broken();
    let blocked = caller.say_with("hello", false, in_talk()).await;
    blocked.assert_wrong(BUSY);
    assert_eq!(agent.requests().len(), 1);
    let claim = sessions.state(TALK, "_foundry_conversation_claim");
    assert_eq!(claim, Some(json!(failed.id())));
}

#[tokio::test]
async fn test_cancelled_service_conversation_does_not_release_claim() {
    let (caller, sessions, agent) = failing(Act::Wait(vec![]));
    let named = caller.with_header("x-agent-response-id", PARENT);
    let mut body = ask("hello", false);
    body["conversation"] = json!(TALK);
    body["background"] = json!(true);
    read(named.open(&body).await).await;
    agent.until_open(1).await;
    let path = format!("/responses/{PARENT}/cancel");
    assert_eq!(caller.ask("POST", &path, "").await.status(), 200);
    assert_eq!(caller.until_done(PARENT).await["status"], "cancelled");
    until(|| agent.open_runs() == 0).await;
    let claim = sessions.state(TALK, "_foundry_conversation_claim");
    assert_eq!(claim, Some(json!(PARENT)));
    let retry = caller.say_with("hello", false, in_talk()).await;
    retry.assert_wrong(BUSY);
    assert_eq!(agent.requests().len(), 1);
}

#[tokio::test]
async fn test_conflict_is_recognized_by_type_not_by_message_text() {
    let sessions = Sessions::default();
    let text = "Another request advanced this agent session; reload before writing.";
    sessions.fail_save(Some(Error::new(ErrorKind::Storage, text)));
    let host = host(&crate::support::says("ok")).sessions(Arc::new(sessions));
    let reply = Caller::local(host)
        .say_with("hello", false, in_talk())
        .await;
    reply.assert_broken();
}

#[tokio::test]
async fn test_conversation_write_conflict_keeps_response_snapshot() {
    let replicas = Replicas::new();
    replicas.put(TALK, None).await;
    let gate = Arc::new(Semaphore::new(0));
    let words = Act::Stream(text_updates("m", &["ok"]));
    let agent = agent(Act::Gate(vec![], Arc::clone(&gate), Box::new(words)));
    let caller = replicas.caller(&agent, HistorySource::Host);
    let named = caller.with_header("x-agent-response-id", PARENT);
    let other = async {
        agent.until_open(1).await;
        replicas_write(&replicas).await;
        gate.add_permits(1);
    };
    let (reply, ()) = tokio::join!(named.say_with("hello", false, in_talk()), other);
    assert_eq!(reply.failure().0, "conversation_locked");
    let snapshot = replicas.get(PARENT).await;
    assert_eq!(snapshot.get::<Value>("runs").unwrap(), Some(json!(1)));
    let head = replicas.get(TALK).await;
    assert_eq!(head.get::<Value>("runs").unwrap(), None);
}

/// Another program goes on in the conversation meanwhile.
async fn replicas_write(replicas: &Replicas) {
    let (store, key) = (replicas.store(), session_key(None, TALK).unwrap());
    let head = store.load(&key).await.unwrap().unwrap();
    head.set("other", true);
    store.save(&key, &head).await.unwrap();
}
