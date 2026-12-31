//! What a host tells an agent about a conversation that the host keeps.

use agent_framework_types::Message;

/// A fact about a conversation that no run tells, see [`Agent::note`](crate::Agent::note).
///
/// A part that decides by the origin of a message needs these facts: a run gets all messages from the host, and cannot see which ones
/// the host kept itself and which ones a client only says are old.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum HostNote<'a> {
    /// These messages of the conversation come from the store of the host. A host never says this about a message that a client sent,
    /// also when the client calls it an old one.
    Kept(&'a [&'a Message]),
    /// These messages are the conversation from now on, and the host stores them before a run has read them. Messages that are
    /// [`Kept`](Self::Kept) can be among them.
    Added(&'a [&'a Message]),
    /// A person closed the questions with these ids, and no run tells it.
    Closed(&'a [&'a str]),
}
