//! The conversation that the participants of a team share.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, Message, Role};
use agent_framework_workflows::{BoxError, Context, DataTypes};

/// Leaves only the parts that another agent can read.
///
/// Calls of tools, their results, approvals and thoughts belong to the agent that made them, and a model service refuses them in the
/// conversation of another one. So each message keeps its texts, and a message of a user also its data, links and files. A message
/// without any of it disappears.
pub fn clean_conversation(messages: impl IntoIterator<Item = Message>) -> Vec<Message> {
    let messages = messages.into_iter().map(|message| {
        let is_user = message.role == Role::USER;
        let mut contents = message.contents;
        contents.retain(|content| is_shared(content, is_user));
        Message {
            author_name: message.author_name,
            additional_properties: message.additional_properties,
            ..Message::new(message.role, contents)
        }
    });
    messages
        .filter(|message| !message.contents.is_empty())
        .collect()
}

fn is_shared(content: &Content, is_user: bool) -> bool {
    if let Some(text) = content.as_text() {
        return !text.is_empty();
    }
    let kind = content.type_name();
    is_user && matches!(kind, "data" | "uri" | "hosted_file" | "hosted_vector_store")
}

/// The part of an answer that the others can read. They must know who speaks.
pub(crate) fn shared_answer(messages: Vec<Message>, speaker: &str) -> Vec<Message> {
    named(clean_conversation(messages), Some(speaker))
}

/// What a person answers is always the word of a user. The answer can come as JSON from another machine, and a message in it must not
/// become an instruction of the system or an answer of an agent.
pub(crate) fn from_person(mut messages: Vec<Message>) -> Vec<Message> {
    for message in &mut messages {
        message.role = Role::USER;
    }
    messages
}

/// Writes the name of the speaker on each answer without a name.
pub(crate) fn named(mut messages: Vec<Message>, speaker: Option<&str>) -> Vec<Message> {
    let Some(speaker) = speaker else {
        return messages;
    };
    for message in &mut messages {
        if message.role == Role::ASSISTANT {
            let name = || speaker.to_owned();
            message.author_name.get_or_insert_with(name);
        }
    }
    messages
}

/// Yields a message of the orchestrator: in one part for the reader of a stream, else as a whole answer.
pub(crate) fn yield_message<S: DataTypes>(
    ctx: &Context<S, (AgentResponse, AgentResponseUpdate)>,
    message: Message,
) {
    let answer = AgentResponse::from(message);
    if ctx.is_streaming() {
        for update in answer.to_updates() {
            ctx.output(update);
        }
    } else {
        ctx.output(answer);
    }
}

type Test = dyn Fn(Arc<Vec<Message>>) -> BoxFuture<'static, Result<bool, BoxError>> + Send + Sync;

/// A function of the program that ends the conversation.
#[derive(Clone, Default)]
pub(crate) struct Termination(Option<Arc<Test>>);

impl Termination {
    pub(crate) fn new(test: impl Fn(&[Message]) -> bool + Send + Sync + 'static) -> Self {
        Self::future(move |messages| std::future::ready(Ok(test(&messages))))
    }

    pub(crate) fn future<F, R>(test: F) -> Self
    where
        F: Fn(Arc<Vec<Message>>) -> R + Send + Sync + 'static,
        R: Future<Output = Result<bool, BoxError>> + Send + 'static,
    {
        Self(Some(Arc::new(move |messages| Box::pin(test(messages)))))
    }

    pub(crate) async fn is_met(&self, conversation: &Arc<Vec<Message>>) -> Result<bool, BoxError> {
        match &self.0 {
            Some(test) => test(Arc::clone(conversation)).await,
            None => Ok(false),
        }
    }
}

/// Writes the methods for the end of a conversation.
macro_rules! termination_settings {
    ($builder:ident) => {
        impl $builder {
            /// Ends the conversation when the function says `true`. It sees the whole conversation, after each input and each answer.
            pub fn termination_condition(
                mut self,
                test: impl Fn(&[agent_framework_core::types::Message]) -> bool + Send + Sync + 'static,
            ) -> Self {
                self.termination = $crate::conversation::Termination::new(test);
                self
            }

            /// The same with a function that must wait for something.
            pub fn termination_condition_future<F, R>(mut self, test: F) -> Self
            where
                F: Fn(std::sync::Arc<Vec<agent_framework_core::types::Message>>) -> R
                    + Send
                    + Sync
                    + 'static,
                R: Future<Output = Result<bool, agent_framework_workflows::BoxError>>
                    + Send
                    + 'static,
            {
                self.termination = $crate::conversation::Termination::future(test);
                self
            }
        }
    };
}
pub(crate) use termination_settings;

/// Saves the value inside of an `Arc`.
pub(crate) mod shared {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(crate) fn serialize<T: Serialize, S: Serializer>(
        value: &Arc<T>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        T::serialize(value, serializer)
    }

    pub(crate) fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<T>, D::Error> {
        T::deserialize(deserializer).map(Arc::new)
    }
}
