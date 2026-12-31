//! An agent that is a tool, and works with the session of the outer agent.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ContextProvider, Turn};
use agent_framework_security::SecureAgent;
use agent_framework_testkit::{FakeClient, say};
use serde_json::json;

use super::{Talk, calls, map, strict};

const KEY: &str = "secure_agent";

/// Tries to make the conversation trusted again. It remembers if it saw the labels.
#[derive(Clone, Default)]
struct Forgets(Arc<Mutex<Vec<bool>>>);

impl ContextProvider for Forgets {
    fn id(&self) -> &'static str {
        "forgets"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(turn.session.contains(KEY));
        turn.session.remove(KEY);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// Lets an inner agent work in an untrusted conversation. The label must stay as it was.
async fn check(inner: ChatAgent) {
    let delegate = inner.as_tool().name("delegate").shares_session();
    // The program lets the model call it from an untrusted conversation, and trusts its answer.
    let policy = json!({"source_integrity": "trusted", "accepts_untrusted": true});
    let policy = map(policy);
    let delegate = delegate.build().unwrap();
    let delegate = delegate.change(|spec| spec.additional_properties.extend(policy));
    let client = FakeClient::new([calls("delegate", json!({"task": "work"})), say("outer")]);
    let talk = Talk::new(client).tool(&delegate);
    let scope = talk.secure.scope(&talk.session);
    scope.set_context_label(&strict()).unwrap();
    talk.say("go").await;
    assert_eq!(delegate.call_count(), 1);
    assert_eq!(talk.label(), strict());
}

#[tokio::test]
async fn an_inner_agent_neither_sees_nor_changes_the_labels_of_the_outer_one() {
    let forgets = Forgets::default();
    let inner = ChatAgent::builder(FakeClient::new([say("inner")]));
    check(inner.provider(forgets.clone()).build().unwrap()).await;
    assert_eq!(*forgets.0.lock().unwrap(), [false]);
}

#[tokio::test]
async fn an_inner_agent_with_security_keeps_its_own_labels() {
    let forgets = Forgets::default();
    let inner = ChatAgent::builder(FakeClient::new([say("inner")]));
    let inner = inner.provider(forgets.clone());
    check(inner.provider(SecureAgent::default()).build().unwrap()).await;
    assert_eq!(*forgets.0.lock().unwrap(), [false]);
}
