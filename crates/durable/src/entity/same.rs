//! Whether two agents can share one entity.

use std::sync::Arc;

use agent_framework_core::types::Result;

use super::{DurableAgent, Settings};
use crate::names::AddressVersion;

impl DurableAgent {
    /// The names of its entities. The settings are good.
    pub(crate) fn entities(&self) -> Result<Vec<String>> {
        self.0.check()?;
        let old = self.0.old_sessions.as_ref();
        let versions = old.map(|_| AddressVersion::V1).into_iter();
        let versions = versions.chain([self.0.version]);
        versions.map(|version| version.name(&self.0.name)).collect()
    }

    /// Whether both treat a conversation in the same way. The agents inside are not compared.
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        let (one, two): (&Settings, &Settings) = (&self.0, &other.0);
        let listeners = match (&one.listener, &two.listener) {
            (Some(one), Some(two)) => Arc::ptr_eq(one, two),
            (one, two) => one.is_none() && two.is_none(),
        };
        let journals = match (&one.journal, &two.journal) {
            (Some(one), Some(two)) => one.is_like(two),
            (one, two) => one.is_none() && two.is_none(),
        };
        let old = match (&one.old_sessions, &two.old_sessions) {
            (Some(one), Some(two)) => one.is_like(two),
            (one, two) => one.is_none() && two.is_none(),
        };
        listeners
            && journals
            && old
            && one.version == two.version
            && one.history == two.history
            && one.retention == two.retention
            && one.state_limit == two.state_limit
            && one.window == two.window
            && one.proofs == two.proofs
            && one.time_to_live == two.time_to_live
            && one.check_pause == two.check_pause
    }
}
