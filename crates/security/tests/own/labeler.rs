//! The program says the labels of the providers.

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, ChatContext, ContextProvider, MiddlewareSet, Turn, from_fn};
use agent_framework_security::{Label, SecureAgent};
use agent_framework_testkit::{FakeClient, say};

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

/// The history of the framework is there too, also when the program names only the labels.
#[tokio::test]
async fn the_history_of_the_framework_needs_no_answer_of_the_program() {
    let secure = SecureAgent::default().message_labeler(|_, _| Label::default());
    let talk = Talk::with(FakeClient::new([say("one"), say("two")]), secure);
    talk.say("Hello").await;
    talk.say("Again").await;
    let request = &talk.client.requests()[1];
    let texts: Vec<String> = request.messages.visible().map(Message::text).collect();
    assert_eq!(texts, ["Hello", "one", "Again"]);
    assert_eq!(talk.label(), Label::default());
}

/// The provider looks at the messages, and never puts one back that the program took out.
#[tokio::test]
async fn a_message_that_a_middleware_removed_stays_away() {
    let redacts = from_fn(|call: &mut ChatContext, next| {
        Box::pin(async move {
            call.request.messages = vec![Message::user("redacted")].into();
            next.run(call).await
        })
    });
    let set = MiddlewareSet::default().with_chat(redacts);
    let talk = Talk::new(FakeClient::new([say("one"), say("two")]));
    let talk = talk.build(|agent| agent.save_each_call(true).middleware(set));
    for input in ["secret one", "secret two"] {
        talk.say(input).await;
    }
    for request in talk.client.requests() {
        let texts: Vec<String> = request.messages.visible().map(Message::text).collect();
        assert_eq!(texts, ["redacted"]);
    }
}

/// A program puts a mail into the session while it waits. The provider asks about it, and what the mail says does not count.
#[tokio::test]
async fn it_is_asked_about_a_message_that_comes_later() {
    let secure = SecureAgent::default().message_labeler(|source, message| {
        assert_eq!((source, message.text().as_str()), ("late_messages", "mail"));
        strict()
    });
    let talk = Talk::with(FakeClient::new([say("one")]), secure);
    agent_framework_engine::enqueue_messages(&talk.session, Message::user("mail")).unwrap();
    talk.say("Hi").await;
    assert_eq!(talk.label(), strict());
}
