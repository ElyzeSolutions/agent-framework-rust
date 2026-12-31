//! Names of Graph. They are open: the service can use one that this version does not know.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

macro_rules! open_name {
    ($(#[$about:meta])* $name:ident { $($(#[$doc:meta])* $constant:ident = $text:literal,)* }) => {
        $(#[$about])*
        ///
        /// Capital letters do not matter when two names are compared.
        #[derive(Debug, Clone, Serialize, Deserialize)]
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

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.0.eq_ignore_ascii_case(&other.0)
            }
        }

        impl Eq for $name {}

        impl From<String> for $name {
            fn from(name: String) -> Self {
                Self(Cow::Owned(name))
            }
        }
    };
}

open_name! {
    /// What somebody does with a content.
    Activity {
        /// Nobody knows it.
        UNKNOWN = "unknown",
        /// A person sends a text.
        UPLOAD_TEXT = "uploadText",
        /// A person sends a file.
        UPLOAD_FILE = "uploadFile",
        /// A person gets a text.
        DOWNLOAD_TEXT = "downloadText",
        /// A person gets a file.
        DOWNLOAD_FILE = "downloadFile",
    }
}

open_name! {
    /// What a policy wants to happen.
    DlpAction {
        /// The content must stop.
        BLOCK_ACCESS = "blockAccess",
        /// The [`RestrictionAction`] says what happens.
        RESTRICT_ACCESS = "restrictAccess",
        /// The person gets a note.
        NOTIFY_USER = "notifyUser",
        /// Something else.
        OTHER = "other",
    }
}

open_name! {
    /// How strict a restriction is.
    RestrictionAction {
        /// The content must stop.
        BLOCK = "block",
        /// The person gets a warning.
        WARN = "warn",
        /// Only a record is written.
        AUDIT = "audit",
        /// Nothing happens.
        ALLOW = "allow",
        /// Something else.
        OTHER = "other",
    }
}

open_name! {
    /// Whether the scopes that the program knows are still right.
    ProtectionScopeState {
        /// They are right.
        NOT_MODIFIED = "notModified",
        /// They changed. The program must ask for them again.
        MODIFIED = "modified",
        /// Only for services that are newer than this list.
        UNKNOWN_FUTURE_VALUE = "unknownFutureValue",
    }
}

open_name! {
    /// When the service must look at a content.
    ExecutionMode {
        /// Before the content goes on.
        EVALUATE_INLINE = "evaluateInline",
        /// At any time. The content goes on.
        EVALUATE_OFFLINE = "evaluateOffline",
        /// Only for services that are newer than this list.
        UNKNOWN_FUTURE_VALUE = "unknownFutureValue",
    }
}

open_name! {
    /// How the service groups the scopes in its answer.
    PolicyPivotProperty {
        /// Not at all.
        NONE = "none",
        /// By activity.
        ACTIVITY = "activity",
        /// By place.
        LOCATION = "location",
        /// Only for services that are newer than this list.
        UNKNOWN_FUTURE_VALUE = "unknownFutureValue",
    }
}
