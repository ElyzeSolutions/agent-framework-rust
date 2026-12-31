//! What the parts of the framework tell about their work.
//!
//! - [`UserAgent`]: the name of the framework in the requests to a service.
//! - [`Telemetry`]: the switches. Spans go to `tracing`, measurements and messages to a [`TelemetrySink`].
//! - [`log_text`] and [`log_private`]: what a log line says about an error, and about a text that can be private.
//! - [`mark_feature_used`]: which features a process used, for that name. [`features`] has their numbers.

mod address;
mod context;
mod failure;
pub mod features;
mod log;
pub mod metrics;
pub mod names;
mod process;
mod sink;
mod switches;
mod usage;
mod user_agent;

pub use address::{Origin, without_secrets};
pub use context::TraceContext;
pub use failure::error_name;
pub use log::{LogPrivate, LogText, log_private, log_text};
pub use metrics::{Amount, AttributeValue, Metric, MetricAttributes, MetricKind};
#[cfg(feature = "testkit")]
pub use process::own::FreshProcess;
pub use sink::{MessageEvent, SPAN_EVENTS, TelemetrySink};
pub use switches::{Conventions, Enable, Telemetry};
pub use usage::{
    FEATURE_LIST_VERSION, FEATURE_MASK_DISABLED, FeatureMask, feature_token, is_approved,
    mark_feature_used, with_token, without_token,
};
pub use user_agent::{PRODUCT, USER_AGENT_DISABLED, UserAgent, add_user_agent_prefix};
