//! What a card may promise.

use agent_framework_a2a::Modes;
use agent_framework_a2a::protocol::AgentCard;
use agent_framework_core::types::{Error, ErrorKind, Result};

pub(crate) fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// Checks the card, and gives its types of parts for messages and for answers.
pub(crate) fn check(card: &AgentCard) -> Result<(Modes, Modes)> {
    let capabilities = &card.capabilities;
    if capabilities.push_notifications == Some(true) {
        return Err(wrong(
            "Foundry A2A hosting does not support push notifications; disable them in the agent card.",
        ));
    }
    if capabilities.extended_agent_card == Some(true) {
        return Err(wrong(
            "Foundry A2A hosting does not serve an authenticated extended agent card; disable it in the agent card.",
        ));
    }
    if card.default_input_modes.is_empty() || card.default_output_modes.is_empty() {
        return Err(wrong(
            "The agent card requires at least one default input mode and output mode.",
        ));
    }
    Ok((
        Modes::new(&card.default_input_modes)?,
        Modes::new(&card.default_output_modes)?,
    ))
}
