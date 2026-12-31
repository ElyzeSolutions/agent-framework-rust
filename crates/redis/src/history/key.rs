//! The key of a list.

use agent_framework_agent::files::safe_name;

/// How the key of a session is made.
#[derive(Clone)]
pub(super) enum Keys {
    /// Everything before the session, each part so that it cannot be mixed up with another one.
    Scoped(String),
    /// The old form: this text, `:` and the session id.
    Plain(String),
}

/// A part that nobody set. No name looks like this.
const ABSENT: &str = "~none";

/// The parts of a scoped key.
pub(super) struct Scope<'a> {
    pub(super) prefix: &'a str,
    pub(super) tenant: Option<&'a str>,
    pub(super) application: &'a str,
    pub(super) agent: Option<&'a str>,
    pub(super) source: &'a str,
}

impl Keys {
    /// No part can have the letter `|`, because each unusual name is written in Base32.
    pub(super) fn scoped(scope: &Scope<'_>) -> Self {
        let optional = |value: Option<&str>, mark| {
            value.map_or_else(|| ABSENT.to_owned(), |value| safe_name(value, mark))
        };
        let parts = [
            safe_name(scope.prefix, "~redis-key-prefix-"),
            "v2".to_owned(),
            optional(scope.tenant, "~redis-tenant-"),
            safe_name(scope.application, "~redis-application-"),
            optional(scope.agent, "~redis-agent-"),
            safe_name(scope.source, "~redis-source-"),
        ];
        Self::Scoped(parts.join("|"))
    }

    /// The id of a session is never empty.
    pub(super) fn of(&self, session: &str) -> String {
        match self {
            Self::Scoped(before) => {
                let session = safe_name(session, "~redis-session-");
                format!("{before}|{session}")
            }
            Self::Plain(prefix) => format!("{prefix}:{session}"),
        }
    }
}
