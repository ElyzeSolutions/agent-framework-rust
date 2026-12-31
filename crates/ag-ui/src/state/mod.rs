//! The state that the agent and the screen share.

mod carrier;
mod merge;

pub(crate) use carrier::markers;
pub use carrier::{
    STATE_CARRIER, StateUpdate, TOOL_RESULT_DISPLAY, TOOL_RESULT_STATE, state_carrier, state_update,
};
pub use merge::{merge_state, state_of_arguments};
