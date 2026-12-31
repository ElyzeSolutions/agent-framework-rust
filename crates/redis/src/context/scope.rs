//! Whose memories a run can see.
//!
//! The index has a digest of each name. So a name cannot change a query, and `Alice` is not `alice`.

use sha2::{Digest, Sha256};

use crate::hex::hex_of;

/// The names that a memory has. The Python version has the same ones.
pub(super) const SCOPES: [&str; 5] = [
    "application_id",
    "agent_id",
    "user_id",
    "thread_id",
    "conversation_id",
];

/// The field in the index for a name.
pub(super) fn field(name: &str) -> String {
    format!("af_scope_v1_{name}")
}

/// The digest of a value. The same value has another one under another name.
pub(super) fn token(name: &str, value: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(format!("agent-framework:redis-context:v1:{name}\0{value}"));
    hex_of(&digest.finalize())
}

/// The people and programs that a provider works for.
#[derive(Debug, Clone, Default)]
pub(super) struct Scope {
    pub(super) application_id: Option<String>,
    pub(super) agent_id: Option<String>,
    pub(super) user_id: Option<String>,
}

impl Scope {
    /// The names that are set, with their values.
    pub(super) fn parts(&self) -> Vec<(&'static str, &str)> {
        let all = [
            ("application_id", &self.application_id),
            ("agent_id", &self.agent_id),
            ("user_id", &self.user_id),
        ];
        let parts = all.into_iter();
        parts
            .filter_map(|(name, value)| Some((name, value.as_deref()?)))
            .collect()
    }

    /// The query for the memories of all these names together.
    pub(super) fn query(&self) -> String {
        let parts = self.parts();
        let parts = parts.iter();
        // Both parts have only letters, digits and `_`.
        let parts =
            parts.map(|(name, value)| format!("@{}:{{{}}}", field(name), token(name, value)));
        format!("({})", parts.collect::<Vec<_>>().join(" "))
    }
}
