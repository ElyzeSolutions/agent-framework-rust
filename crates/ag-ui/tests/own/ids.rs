//! Ids that other programs read too.

use agent_framework_ag_ui::session_id;

/// A server that changes from Python to Rust must find its sessions again.
#[test]
fn the_id_of_a_session_is_the_one_of_python() {
    let scoped = session_id(Some("tenant-ä"), "t\u{7f}😀");
    assert!(
        scoped.ends_with("5e9590303c8dda4ff10ba50b5c69dc33caafc0b234aca341002042fab2ddba5d"),
        "{scoped}"
    );
    let scoped = session_id(None, "ag-ui:v1:x");
    assert!(
        scoped.ends_with("dfe2e2de804ec0695ac7d10c575faac7365af59279e2599368de74c3f2cdc135"),
        "{scoped}"
    );
}
