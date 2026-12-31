//! Which measurements go out.

use opentelemetry_sdk::metrics::{Aggregation, Instrument, Stream};

/// A view that keeps the measurements of the framework and drops the ones of other libraries. Give it to
/// [`Setup::view`](crate::Setup::view).
#[must_use]
pub fn only_framework(instrument: &Instrument) -> Option<Stream> {
    let name = instrument.name();
    let own = ["agent_framework", "gen_ai", "durable.retention."];
    if own.iter().any(|start| name.starts_with(start)) {
        return None;
    }
    let dropped = Stream::builder().with_aggregation(Aggregation::Drop);
    dropped.build().ok()
}
