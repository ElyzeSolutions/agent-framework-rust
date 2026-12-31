//! What a host must know about an agent before it runs it.

use crate::ChatOptions;

/// Who keeps the messages of an agent when nobody says something else.
///
/// A host that keeps the messages itself needs it: it must know whether the model service or a store of the program keeps them too.
#[derive(Debug, Clone, Default)]
pub struct AgentSetup {
    /// The model service keeps the messages when no option says something else.
    pub service_stores: bool,
    /// The options of the agent itself. The options of a run go over them.
    pub options: ChatOptions,
    /// The histories of the agent, in order.
    pub histories: Vec<HistorySetup>,
}

/// What a history of an agent does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistorySetup {
    /// The key of the store.
    pub id: String,
    /// The model gets the messages of the store.
    pub loads: bool,
    /// The store gets messages of a run.
    pub saves: bool,
    /// The messages are in the session, and nowhere else.
    pub in_session: bool,
}

impl AgentSetup {
    /// True when the model service keeps the messages of a run with these options.
    #[must_use]
    pub fn service_keeps(&self, options: &ChatOptions) -> bool {
        let wish = options.store.or(self.options.store);
        wish.unwrap_or(self.service_stores)
    }

    /// True when a store outside of the session gets messages.
    #[must_use]
    pub fn saves_outside(&self) -> bool {
        let mut histories = self.histories.iter();
        histories.any(|history| history.saves && !history.in_session)
    }
}
