//! `core/tests/test_security.py`.

mod labels;
mod messages;
mod variables;

use agent_framework_core::types::JsonMap;
use agent_framework_security::{Confidentiality, Label, PRINCIPALS, Principals};
use serde_json::{Value, json};

/// The JSON of one person.
fn person(user: &str) -> Value {
    json!([{"tenant_id": "tenant-a", "user_id": user}])
}

/// The metadata of a label for one person.
fn person_metadata(user: &str) -> JsonMap {
    JsonMap::from_iter([(PRINCIPALS.to_owned(), person(user))])
}

/// A label for one person.
fn label_for(user: &str) -> Label {
    Label {
        confidentiality: Confidentiality::UserIdentity,
        metadata: person_metadata(user),
        ..Label::default()
    }
}

/// One person as a destination.
fn principals(user: &str) -> Principals {
    Principals::read(&person(user)).unwrap()
}
