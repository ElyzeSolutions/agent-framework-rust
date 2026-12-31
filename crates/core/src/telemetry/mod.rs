//! What the parts of the framework tell about their work.
//!
//! - [`UserAgent`]: the name of the framework in the requests to a service.
//! - [`mark_feature_used`]: which features a process used, for that name. [`features`] has their numbers.

pub mod features;
mod process;
mod usage;
mod user_agent;

#[cfg(feature = "testkit")]
pub use process::own::FreshProcess;
pub use usage::{
    FEATURE_LIST_VERSION, FEATURE_MASK_DISABLED, FeatureMask, feature_token, is_approved,
    mark_feature_used, with_token, without_token,
};
pub use user_agent::{PRODUCT, USER_AGENT_DISABLED, UserAgent, add_user_agent_prefix};
