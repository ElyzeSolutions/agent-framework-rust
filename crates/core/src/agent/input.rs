//! What a caller can give to a run.

use agent_framework_types::{Content, Message};

/// One message or several. A text and a content become one message of a person.
pub trait IntoMessages {
    /// Converts the value.
    fn into_messages(self) -> Vec<Message>;
}

macro_rules! one {
    ($($value:ty)*) => {
        $(impl IntoMessages for $value {
            fn into_messages(self) -> Vec<Message> {
                vec![self.into()]
            }
        })*
    };
}

one!(&str String Content Message);

impl IntoMessages for () {
    /// No new message, for example to go on after an approval that is in the session.
    fn into_messages(self) -> Vec<Message> {
        Vec::new()
    }
}

impl<M: Into<Message>> IntoMessages for Vec<M> {
    /// Each item becomes a message of its own.
    fn into_messages(self) -> Vec<Message> {
        self.into_iter().map(Into::into).collect()
    }
}

impl<M: Into<Message>, const N: usize> IntoMessages for [M; N] {
    /// Each item becomes a message of its own.
    fn into_messages(self) -> Vec<Message> {
        self.into_iter().map(Into::into).collect()
    }
}
