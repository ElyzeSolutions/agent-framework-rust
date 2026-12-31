//! `MagenticManagerTests.cs`

use crate::common::{outputs, streamed};
use crate::magentic::{replay, satisfied, team, warnings};

/// Each call has the whole conversation of the planning.
#[tokio::test]
async fn test_magentic_manager_update_plan_async() {
    let stalled = crate::magentic::ledger(false, true, false, "Worker", "x");
    let answers = [
        "OldFacts",
        "OldPlan",
        &stalled,
        "Facts",
        "Plan",
        &satisfied(),
        "End",
    ];
    let manager = replay(answers);
    let workflow = team(&manager).max_stalls(0).build().unwrap();
    streamed(workflow.run("Task".to_owned())).await;
    let inputs = manager.inputs();
    for (first, facts) in [(0, "OldFacts"), (3, "Facts")] {
        let (one, two) = (&inputs[first], &inputs[first + 1]);
        assert_eq!(one[..], two[..one.len()]);
        assert_eq!(two[one.len()], facts);
        assert_eq!(two.len(), one.len() + 2);
    }
    assert!(inputs[3].last().unwrap().contains("OldFacts"));
    // After the reset, the history has nothing.
    assert_eq!((inputs[0].len(), inputs[3].len()), (2, 1));
}

/// The orchestrator begins again after three wrong answers.
#[tokio::test]
async fn test_magentic_manager_update_progress_ledger_async() {
    let required = [
        "is_request_satisfied",
        "is_in_loop",
        "is_progress_being_made",
        "instruction_or_question",
        "next_speaker",
    ];
    for failures in 0..=4 {
        let mut answers = vec!["Facts".to_owned(), "Plan".to_owned()];
        for (place, missing) in required.iter().take(failures).enumerate() {
            if place == 3 {
                answers.extend(["Facts".to_owned(), "Plan".to_owned()]);
            }
            answers.push(crate::magentic::work("go").replace(missing, "other"));
        }
        if failures == 3 {
            answers.extend(["Facts".to_owned(), "Plan".to_owned()]);
        }
        answers.extend([satisfied(), "End".to_owned()]);
        let manager = replay(answers);
        let events = streamed(team(&manager).build().unwrap().run("Task".to_owned())).await;
        assert_eq!(outputs(&events)[0].1, "End");
        let warnings = warnings(&events);
        assert_eq!(warnings.len(), failures, "{warnings:?}");
        for (warning, missing) in warnings.iter().zip(required).take(2) {
            assert!(warning.contains(missing), "{warning}");
        }
    }
}
