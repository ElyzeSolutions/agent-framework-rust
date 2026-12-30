//! Names that are open: a provider can use one that this version does not know.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! open_name {
    ($(#[$about:meta])* $name:ident { $($(#[$doc:meta])* $constant:ident = $text:literal,)* }) => {
        $(#[$about])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Cow<'static, str>);

        impl $name {
            $($(#[$doc])* pub const $constant: Self = Self(Cow::Borrowed($text));)*

            /// The name as it is in JSON.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<&'static str> for $name {
            fn from(name: &'static str) -> Self {
                Self(Cow::Borrowed(name))
            }
        }

        impl From<String> for $name {
            fn from(name: String) -> Self {
                Self(Cow::Owned(name))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.0 == other
            }
        }

        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                self.0 == *other
            }
        }
    };
}

open_name! {
    /// Who wrote a message.
    Role {
        /// Instructions for the model.
        SYSTEM = "system",
        /// Instructions of the program, for providers that know this role.
        DEVELOPER = "developer",
        /// A person.
        USER = "user",
        /// The model.
        ASSISTANT = "assistant",
        /// Results of tools.
        TOOL = "tool",
    }
}

open_name! {
    /// Why the model stopped.
    FinishReason {
        /// The answer is complete.
        STOP = "stop",
        /// The answer reached the limit for its length.
        LENGTH = "length",
        /// The model wants to call tools.
        TOOL_CALLS = "tool_calls",
        /// A filter of the provider stopped the answer.
        CONTENT_FILTER = "content_filter",
    }
}

open_name! {
    /// What a text of the model is for. A model that says nothing about it gives texts without a phase.
    Phase {
        /// The model tells what it does. The answer comes later.
        COMMENTARY = "commentary",
        /// The answer.
        FINAL_ANSWER = "final_answer",
    }
}
