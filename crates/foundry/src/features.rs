//! The numbers of this crate in the usage token, see [`agent_framework_transport::usage`].

/// The chat client.
pub(crate) const CHAT_CLIENT: u8 = 48;

/// The client of an agent of the service.
pub(crate) const AGENT: u8 = 49;

/// The memory.
pub(crate) const MEMORY: u8 = 50;

/// The embedding client.
pub(crate) const EMBEDDINGS: u8 = 51;

/// The evaluations.
pub(crate) const EVALS: u8 = 52;

/// Only these hosts, and the hosts below them, get the usage token.
pub(crate) const HOSTS: [&str; 3] = [
    "inference.ai.azure.com",
    "openai.azure.com",
    "services.ai.azure.com",
];
