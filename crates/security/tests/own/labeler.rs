//! The program says the labels of the providers.

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Turn};
use agent_framework_security::{Label, SecureAgent};
use agent_framework_testkit::FakeClient;

use super::{Talk, strict};

struct Notes;

impl ContextProvider for Notes {
    fn id(&self) -> &'static str {
        "notes"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_messages("notes", [Message::user("a note")]);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The place of the provider in the list does not matter: it looks when all of them are ready.
#[tokio::test]
async fn it_also_sees_a_provider_that_comes_later() {
    for is_later in [true, false] {
        let secure = SecureAgent::default().message_labeler(|source, message| {
            assert_eq!((source, message.text().as_str()), ("notes", "a note"));
            strict()
        });
        let secure = std::sync::Arc::new(secure);
        let agent = agent_framework_agent::ChatAgent::builder(FakeClient::default());
        let agent = if is_later {
            agent
                .shared_provider(std::sync::Arc::clone(&secure) as _)
                .provider(Notes)
        } else {
            agent
                .provider(Notes)
                .shared_provider(std::sync::Arc::clone(&secure) as _)
        };
        let mut talk = Talk::new(FakeClient::default());
        (talk.agent, talk.secure) = (agent, secure);
        talk.say("Hi").await;
        assert_eq!(talk.label(), strict());
    }
}

#[tokio::test]
async fn without_a_labeler_a_provider_of_the_program_is_trusted() {
    let talk = Talk::new(FakeClient::default()).build(|agent| agent.provider(Notes));
    talk.say("Hi").await;
    assert_eq!(talk.label(), Label::default());
}
