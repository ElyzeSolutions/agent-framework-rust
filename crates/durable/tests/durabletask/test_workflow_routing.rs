//! The edges of a workflow in the scheduler.

use agent_framework_workflows::{Condition, Selection, Switch, Workflow, WorkflowBuilder};

use crate::bench::{Notes, emitter, noted};

/// Chooses these targets.
fn selecting(notes: &Notes, chosen: &'static [&'static str]) -> Workflow {
    let source = emitter("source", None, 1);
    let (left, right) = (noted("target_a", notes), noted("target_b", notes));
    let other = noted("other_target", notes);
    let choose = Selection::new("choose", move |_: &String, targets: &[String]| {
        assert_eq!(targets, ["target_a", "target_b"]);
        chosen.iter().map(|id| (*id).to_owned()).collect()
    });
    let build = WorkflowBuilder::new(&source)
        .name("routing")
        .edge(&source, &other);
    let build = build.fan_out_select(&source, [&left, &right], choose);
    build.build().unwrap()
}

mod test_selector_target_validation {
    use serde_json::json;

    use super::{Condition, Notes, Switch, WorkflowBuilder, emitter, noted, selecting};
    use crate::bench::{Bench, both};

    #[tokio::test]
    async fn test_invalid_selection_matches_core() {
        let wrong: [&'static [&'static str]; 5] = [
            &["other_target"],
            &["target_a", "other_target"],
            &["other_target", "target_a"],
            &["missing"],
            &[""],
        ];
        for chosen in wrong {
            let notes = Notes::default();
            let core = selecting(&notes, chosen)
                .run("go".to_owned())
                .await
                .unwrap_err();
            let mut bench = Bench::new(move || selecting(&notes, chosen));
            let turn = bench.run("routing", "root", json!("go")).await;
            assert_eq!(turn.failure(), core.to_string());
            // The error comes before the next step, also for the targets that are right.
            assert_eq!(bench.steps, ["dafx-routing-source"]);
        }
    }

    #[tokio::test]
    async fn test_valid_selection_preserves_order_and_duplicates() {
        let right: [&'static [&'static str]; 4] =
            [&[], &["target_a"], &["target_b"], &["target_b", "target_a"]];
        for chosen in right {
            let (_, bench, _) = both(move |notes| selecting(notes, chosen)).await;
            let mut expected = vec!["dafx-routing-source".to_owned()];
            expected.push("dafx-routing-other_target".to_owned());
            expected.extend(chosen.iter().map(|id| format!("dafx-routing-{id}")));
            assert_eq!(bench.steps, expected);
        }
        // `both` compares how often a target runs that the choice has two times.
        both(|notes| selecting(notes, &["target_a", "target_a"])).await;
    }

    #[tokio::test]
    async fn test_without_selector_broadcasts() {
        let make = |notes: &Notes| {
            let source = emitter("source", None, 1);
            let targets = [noted("target_a", notes), noted("target_b", notes)];
            let build = WorkflowBuilder::new(&source).name("routing");
            build.fan_out(&source, &targets).build().unwrap()
        };
        let (notes, ..) = both(make).await;
        assert_eq!(notes, ["target_a:source<source", "target_b:source<source"]);
    }

    #[tokio::test]
    async fn test_other_source_does_not_invoke_selector() {
        let make = |notes: &Notes| {
            let (source, other) = (emitter("source", None, 1), emitter("other", None, 0));
            let never = Condition::new("never", |_: &String| -> bool {
                unreachable!("the condition belongs to another source")
            });
            let switch = Switch::new().case(never, &noted("target_a", notes));
            let switch = switch.otherwise(&noted("target_b", notes));
            let build = WorkflowBuilder::new(&source)
                .name("routing")
                .edge(&source, &other);
            build.switch(&other, switch).build().unwrap()
        };
        let (notes, ..) = both(make).await;
        assert_eq!(notes, [""; 0]);
    }
}

mod test_evaluate_edge_condition_sync {
    use super::{Condition, Notes, WorkflowBuilder, emitter, noted};
    use crate::bench::both;

    async fn sent(condition: Option<Condition>) -> bool {
        let make = move |notes: &Notes| {
            let (source, sink) = (emitter("source", None, 1), noted("sink", notes));
            let build = WorkflowBuilder::new(&source).name("conditions");
            let build = match condition.clone() {
                Some(condition) => build.edge_when(&source, &sink, condition),
                None => build.edge(&source, &sink),
            };
            build.build().unwrap()
        };
        !both(make).await.0.is_empty()
    }

    #[tokio::test]
    async fn test_no_condition_traverses() {
        assert!(sent(None).await);
    }

    #[tokio::test]
    async fn test_sync_true_traverses() {
        assert!(sent(Some(Condition::new("is", |text: &String| text == "source"))).await);
    }

    #[tokio::test]
    async fn test_sync_false_does_not_traverse() {
        assert!(!sent(Some(Condition::new("is", |text: &String| text == "other"))).await);
    }

    #[tokio::test]
    async fn test_async_condition_is_not_traversed() {
        // A condition that is ready at once works. One that waits would give another result after a restart, so the run fails.
        let ready = Condition::future("ready", |_: String| async { Ok(true) });
        assert!(sent(Some(ready)).await);
        let mut bench = crate::bench::Bench::new(|| {
            let (source, sink) = (emitter("source", None, 1), noted("sink", &Notes::default()));
            let slow = Condition::future("slow", |_: String| std::future::pending());
            let build = WorkflowBuilder::new(&source).name("slow");
            build.edge_when(&source, &sink, slow).build().unwrap()
        });
        let turn = bench.run("slow", "root", serde_json::json!("go")).await;
        assert!(turn.failure().contains("must not wait"), "{turn:?}");
        assert_eq!(bench.steps, ["dafx-slow-source"]);
    }
}
