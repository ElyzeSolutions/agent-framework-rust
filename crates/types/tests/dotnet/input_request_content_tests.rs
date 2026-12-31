//! `Contents/InputRequestContentTests.cs`

use agent_framework_types::Content;

use crate::support::{calls, come_back};

/// The kind and the id of the call inside stay, also for a call that the provider runs.
#[test]
fn serialization_derived_types_roundtrips() {
    let requests = calls()
        .into_iter()
        .map(|call| Content::approval_request("r", call));
    come_back(&requests.collect::<Vec<_>>());
}
