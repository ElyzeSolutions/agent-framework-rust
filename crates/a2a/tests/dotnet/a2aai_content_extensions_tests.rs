//! Contents that go to another agent.

use agent_framework_a2a::parts_from_contents;

#[test]
fn to_a2a_parts_with_empty_collection_returns_null() {
    let parts = parts_from_contents([]).unwrap();
    assert_eq!(parts.len(), 0);
}
