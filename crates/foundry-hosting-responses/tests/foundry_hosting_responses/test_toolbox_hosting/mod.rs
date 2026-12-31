//! The tests of `test_toolbox_hosting.py` with a host. The crate `foundry` has the other ones.

mod approval;
mod batch;
mod consent;
mod model;
mod refused;
mod servers;

use agent_framework_foundry_hosting_responses::HistorySource;

/// Both forms of an answer with both keepers of the history.
fn ways() -> impl Iterator<Item = (bool, HistorySource)> {
    let sources = [HistorySource::Host, HistorySource::InferenceService];
    [false, true]
        .into_iter()
        .flat_map(move |is_stream| sources.map(|source| (is_stream, source)))
}
