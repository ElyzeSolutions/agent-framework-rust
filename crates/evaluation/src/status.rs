//! How an evaluation ended. A provider can use a name that this version does not know.

use std::borrow::Cow;
use std::fmt;

macro_rules! status {
    ($(#[$about:meta])* $name:ident { $($(#[$doc:meta])* $constant:ident = $text:literal,)* }) => {
        $(#[$about])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(Cow<'static, str>);

        impl $name {
            $($(#[$doc])* pub const $constant: Self = Self(Cow::Borrowed($text));)*

            /// The name.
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
    };
}

status! {
    /// How the evaluation of one item ended.
    ItemStatus {
        /// The item is good.
        PASS = "pass",
        /// At least one evaluator says that the item is not good.
        FAIL = "fail",
        /// The evaluation itself failed. It says nothing about the item.
        ERROR = "error",
    }
}

status! {
    /// How a run of an evaluator ended.
    RunStatus {
        /// All items have a result.
        COMPLETED = "completed",
        /// The run failed.
        FAILED = "failed",
        /// Somebody stopped the run.
        CANCELED = "canceled",
        /// The run took longer than its limit.
        TIMEOUT = "timeout",
        /// A part of a joined run is not complete.
        PARTIAL = "partial",
    }
}
