//! The name of a session.

use std::collections::BTreeSet;

use agent_framework_testkit::ActingAgent;
use serde_json::json;

use super::host;
use crate::support::sessions::Sessions;
use crate::support::{Caller, hosted};

struct Service {
    agent: ActingAgent,
    sessions: Sessions,
    caller: Caller,
}

/// A host in the service whose settings have this session.
fn service(session: &str) -> Service {
    let (agent, sessions) = (ActingAgent::saying("hi"), Sessions::default());
    let caller = Caller::new(host(&agent, &sessions), hosted(session));
    Service {
        caller: caller.as_user("user-1", "call-1"),
        agent,
        sessions,
    }
}

impl Service {
    /// The id of the session that the last run got.
    fn id(&self) -> String {
        let requests = self.agent.requests();
        let session = requests.last().unwrap().session.clone().unwrap();
        session.id().to_owned()
    }

    async fn refuses(&self, caller: &Caller, text: &str) {
        let (status, code, message) = caller.say("Hi", false).await.failure();
        assert_eq!((status, code.as_str()), (500, "request_preparation_failed"));
        assert!(message.contains(text), "{message}");
        assert!(self.agent.requests().is_empty() && self.sessions.contexts().is_empty());
    }
}

#[tokio::test]
async fn test_local_returns_session_id() {
    let sessions = Sessions::default();
    let caller = Caller::local(host(&ActingAgent::saying("hi"), &sessions));
    caller.with_session("sess-1").say("Hi", false).await.text();
    assert_eq!(sessions.loads(), ["sess-1"]);
}

#[tokio::test]
async fn test_local_ignores_user_id() {
    let sessions = Sessions::default();
    let caller = Caller::local(host(&ActingAgent::saying("hi"), &sessions));
    let caller = caller.with_session("sess-1").as_user("user-1", "call-1");
    caller.say("Hi", false).await.text();
    assert_eq!(sessions.loads(), ["sess-1"]);
}

#[tokio::test]
async fn test_hosted_requires_user_id() {
    let service = service("sess-1");
    let nobody = Caller::new(host(&service.agent, &service.sessions), hosted("sess-1"));
    let nobody = nobody.with_session("sess-1");
    let nobody = nobody.with_header("x-agent-foundry-call-id", "call-1");
    service.refuses(&nobody, "missing user_id").await;
    let blank = nobody.with_header("x-agent-user-id", "");
    service.refuses(&blank, "missing user_id").await;
}

#[tokio::test]
async fn test_hosted_returns_composite_key() {
    let service = service("sess-1");
    let caller = service.caller.with_session("sess-1");
    caller.say("Hi", false).await.text();
    assert_eq!(service.id(), r#"["sess-1","user-1"]"#);
    assert_eq!(
        service.sessions.loads(),
        [r#"sandbox=sess-1|user=user-1|["sess-1","user-1"]"#]
    );
}

#[tokio::test]
async fn test_hosted_uses_platform_session_when_context_omits_it() {
    let service = service("sess-1");
    service
        .caller
        .without_session()
        .say("Hi", false)
        .await
        .text();
    assert_eq!(service.id(), r#"["sess-1","user-1"]"#);
}

#[tokio::test]
async fn test_hosted_rejects_a_different_request_session() {
    let service = service("sess-1");
    let caller = service.caller.with_session("caller-session");
    service.refuses(&caller, "does not match").await;
}

#[tokio::test]
async fn test_hosted_requires_platform_call_id() {
    let service = service("sess-1");
    let caller = Caller::new(host(&service.agent, &service.sessions), hosted("sess-1"));
    let caller = caller
        .with_session("sess-1")
        .with_header("x-agent-user-id", "user-1");
    service
        .refuses(&caller, "trusted user ID and call ID")
        .await;
}

/// The values that can be in a header.
#[tokio::test]
async fn test_hosted_keys_and_session_ids_preserve_identifier_values() {
    let ids = [
        "part",
        "part:part",
        "part,part",
        "[part]",
        "part\"\\",
        "é",
        r"\u00e9",
        " part ",
    ];
    let mut keys = BTreeSet::new();
    for session in ids {
        let service = service(session);
        for user in ids {
            let caller = service.caller.without_session().as_user(user, "call-1");
            caller.say("Hi", false).await.text();
            let id = service.id();
            // The same text as `json.dumps` of Python: only ASCII.
            assert!(id.is_ascii());
            let both: [String; 2] = serde_json::from_str(&id).unwrap();
            assert_eq!(both, [session, user]);
            assert!(keys.insert(id));
        }
    }
    assert_eq!(keys.len(), ids.len() * ids.len());
    assert!(keys.contains(&json!(["part", "part"]).to_string()));
}
