//! The parts of a server that the program writes itself.

mod card;
mod modes;
mod run;
mod value;
#[cfg(feature = "workflows")]
mod workflow;

pub use card::CardBuilder;
pub use modes::Modes;
pub use run::{RunOutput, a2a_from_run, a2a_to_run};
pub use value::{A2AValue, ValueKind, a2a_from_values, a2a_to_input, a2a_to_value};
#[cfg(feature = "workflows")]
pub use workflow::{a2a_from_workflow, a2a_to_workflow};

use agent_framework_core::types::{Error, ErrorKind};

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}
