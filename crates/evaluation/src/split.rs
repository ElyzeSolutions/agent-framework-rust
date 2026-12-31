//! Splits a conversation into a question and an answer.

use agent_framework_core::types::{Message, Role};

/// Says where the answer starts in a conversation.
///
/// Each function that takes the messages and gives a number is a splitter:
///
/// ```
/// use agent_framework_core::types::Message;
/// use agent_framework_evaluation::{ConversationSplit, ConversationSplitter, EvalItem};
///
/// // The answer starts before the call of the memory, to see whether the agent asks for the right thing.
/// let before_memory = |messages: &[Message]| {
///     let calls_memory = |message: &Message| {
///         let mut calls = message.contents.iter().filter_map(|content| content.as_function_call());
///         calls.any(|call| call.name == "retrieve_memory")
///     };
///     let place = messages.iter().position(calls_memory);
///     place.unwrap_or_else(|| ConversationSplit::LastTurn.question_length(messages))
/// };
/// let item = EvalItem::new(vec![Message::user("Hello"), Message::assistant("Hi")]);
/// let (question, answer) = item.split_with(&before_memory);
/// assert_eq!((question.len(), answer.len()), (1, 1));
/// ```
pub trait ConversationSplitter: Send + Sync {
    /// How many messages from the start belong to the question. All others belong to the answer. A number that is too large means all
    /// messages.
    fn question_length(&self, conversation: &[Message]) -> usize;
}

impl<F: Fn(&[Message]) -> usize + Send + Sync> ConversationSplitter for F {
    fn question_length(&self, conversation: &[Message]) -> usize {
        self(conversation)
    }
}

/// The usual ways to split a conversation. Without a message of a person, all messages belong to the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ConversationSplit {
    /// The question ends with the last message of a person. This asks: was the last answer good?
    #[default]
    LastTurn,
    /// The question ends with the first message of a person. This asks: did the whole conversation help the person?
    Full,
}

impl ConversationSplitter for ConversationSplit {
    fn question_length(&self, conversation: &[Message]) -> usize {
        let is_person = |message: &Message| message.role == Role::USER;
        let place = match self {
            Self::LastTurn => conversation.iter().rposition(is_person),
            Self::Full => conversation.iter().position(is_person),
        };
        place.map_or(0, |place| place + 1)
    }
}
