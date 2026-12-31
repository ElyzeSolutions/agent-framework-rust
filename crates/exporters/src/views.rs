//! Which measurements go out.

use opentelemetry_sdk::metrics::{Aggregation, Instrument, Stream};

/// A view that keeps the measurements of the framework and drops the ones of other libraries. Give it to
/// [`Setup::view`](crate::Setup::view).
#[must_use]
pub fn only_framework(instrument: &Instrument) -> Option<Stream> {
    let name = instrument.name();
    if name.starts_with("agent_framework") || name.starts_with("gen_ai") {
        return None;
    }
    let dropped = Stream::builder().with_aggregation(Aggregation::Drop);
    dropped.build().ok()
}
