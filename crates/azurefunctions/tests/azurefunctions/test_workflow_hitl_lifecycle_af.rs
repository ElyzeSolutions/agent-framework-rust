use agent_framework_durable::backend::RunPhase;
use serde_json::{Value, json};

use crate::stage::{Stage, child, echoing, stage, state, waiting};

/// `root` with these inner runs in its status.
fn host(runs: &Value) -> (Stage, String) {
    let host = stage(echoing("lifecycle"));
    let current = child("root", "sub", 1);
    let mut root = state("root", "dafx-lifecycle", RunPhase::Running);
    root.status = Some(json!({"subworkflows": {"sub": runs}}));
    let mut inner = state(&current, "dafx-lifecycle", RunPhase::Running);
    inner.parent = Some("root".to_owned());
    inner.status = Some(waiting("approval", "gate"));
    host.show([root, inner]);
    (host, current)
}

/// The address of a run that ended never leads to the one that came after it.
#[tokio::test]
async fn test_af_child_lookup_and_discovery_reject_retired_or_legacy_slot() {
    let current = child("root", "sub", 1);
    for (runs, shown) in [
        (json!([current]), &[][..]),
        (json!({"1": current}), &["sub~1~approval"]),
    ] {
        let (host, current) = host(&runs);
        assert_eq!(host.questions("lifecycle").await, shown);
        let code = host
            .reply("lifecycle", "sub~0~approval", &json!("yes"))
            .await;
        assert_eq!(code, 404);
        assert_eq!(host.log().raised, []);
        if !shown.is_empty() {
            let code = host
                .reply("lifecycle", "sub~1~approval", &json!("yes"))
                .await;
            assert_eq!(code, 200);
            let raised = (current, "approval".to_owned(), json!("yes"));
            assert_eq!(host.log().raised, [raised]);
        }
    }
}
