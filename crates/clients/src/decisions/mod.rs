//! Closed questions: layers around their client, and answers as a value of a Rust type.

#[cfg(feature = "schema")]
mod bind;
#[cfg(feature = "schema")]
mod definition;
mod layers;
#[cfg(feature = "schema")]
mod schema;
#[cfg(feature = "schema")]
mod tool;

#[cfg(feature = "schema")]
pub use bind::{Decision, UnansweredQuestions};
#[cfg(feature = "schema")]
pub use definition::{DecisionDefinition, DecisionDefinitionBuilder, DecisionField};
pub use layers::{DecisionClientBuilder, DecisionLayers};
#[cfg(feature = "schema")]
pub use schema::candidates_of;
