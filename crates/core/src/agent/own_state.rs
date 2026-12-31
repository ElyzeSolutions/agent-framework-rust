//! Agents that keep a conversation themselves, for example a workflow.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use agent_framework_types::Result;

use super::{Agent, RunRequest, StateId};
use crate::BoxFuture;

/// What an agent keeps outside of the session of its caller.
///
/// A workflow keeps the conversations and the open questions of its agents itself. So a host that serves several people must give
/// each of them an own one. This part tells the host what there is, and to whom it belongs.
pub trait OwnState: Send + Sync {
    /// The marks of all parts that keep something of a caller, also of the parts inside of others.
    fn owners(&self) -> Vec<OwnerMark>;

    /// The agents that work inside.
    fn agents(&self) -> Vec<Arc<dyn Agent>>;

    /// Takes back open questions that nobody will answer. An id without an open question does nothing.
    ///
    /// The part that asked can go on after that, but the host sees nothing of it. `run` has the tools, the values and the stop token for
    /// this work, and its messages do not count. Without an own version, the questions stay open.
    fn cancel(&self, request_ids: BTreeSet<String>, run: RunRequest) -> BoxFuture<'_, Result<()>> {
        drop((request_ids, run));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// Says to whom something belongs. A copy is the same mark.
///
/// The first one who claims it is the owner, for as long as the thing lives. "Nobody" is an owner of its own: a host that knows no
/// people does not get what belongs to one of them, and the other way round.
#[derive(Clone, Default)]
pub struct OwnerMark {
    name: Arc<OnceLock<Option<String>>>,
    state: StateId,
}

/// Two claims at the same time must not get one half each.
static CLAIMS: Mutex<()> = Mutex::new(());

impl OwnerMark {
    /// A mark without an owner.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Claims all of them for one owner. When one belongs to somebody else, the answer is false and nothing changes.
    #[must_use]
    pub fn claim(all: &[Self], owner: Option<&str>) -> bool {
        let _alone = CLAIMS.lock().unwrap_or_else(PoisonError::into_inner);
        let is_free = |one: &Self| one.name.get().is_none_or(|known| known.as_deref() == owner);
        if !all.iter().all(is_free) {
            return false;
        }
        for one in all {
            one.name.get_or_init(|| owner.map(str::to_owned));
        }
        true
    }

    /// The name of the memory that belongs to the owner. Copies of the mark have the same one, whoever the owner is.
    #[must_use]
    pub fn state_id(&self) -> StateId {
        self.state.clone()
    }
}

/// The owner can be the name of a person.
impl fmt::Debug for OwnerMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnerMark")
            .field("is_claimed", &self.name.get().is_some())
            .finish_non_exhaustive()
    }
}
