#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::support::flow::{Flow, refused, run};

fn send(text: &str) -> Value {
    json!({"kind": "SendActivity", "activity": text})
}

fn named(id: &str, text: &str) -> Value {
    json!({"kind": "SendActivity", "id": id, "activity": text})
}

/// Both in the order that a case asks for.
fn ordered(first: Value, second: Value, is_first: bool) -> Value {
    if is_first {
        json!([first, second])
    } else {
        json!([second, first])
    }
}

/// An `If`, a `ConditionGroup` or a `Foreach` over these items around one action.
fn control(kind: &str, id: Option<&str>, items: Value, child: Value) -> Value {
    let mut control = match kind {
        "If" => json!({"condition": true, "then": [child]}),
        "ConditionGroup" => json!({"conditions": [{"condition": "=true", "actions": [child]}]}),
        _ => json!({"source": items, "actions": [child]}),
    };
    control["kind"] = kind.into();
    if let Some(id) = id {
        control["id"] = id.into();
    }
    control
}

#[tokio::test]
async fn test_unnamed_action_preserves_explicit_id() {
    for explicit_first in [false, true] {
        let id = if explicit_first {
            "SendActivity_1"
        } else {
            "SendActivity_0"
        };
        let actions = ordered(named(id, "explicit"), send("unnamed"), explicit_first);
        let flow = Flow::of(actions);
        let expected = ordered("explicit".into(), "unnamed".into(), explicit_first);
        assert_eq!(json!(flow.run(json!({})).await.outputs()), expected);
        assert!(flow.ids().contains(&id));
    }
}

#[tokio::test]
async fn test_control_flow_internal_ids_preserve_explicit_actions() {
    let cases = [
        ("If", "eval"),
        ("If", "else_pass"),
        ("ConditionGroup", "eval"),
        ("ConditionGroup", "default"),
        ("Foreach", "init"),
        ("Foreach", "next"),
        ("Foreach", "exit"),
    ];
    for (kind, suffix) in cases {
        for explicit_first in [false, true] {
            let id = format!("branch_{suffix}");
            let control = control(kind, Some("branch"), json!([1, 2]), send("control"));
            let flow = Flow::of(ordered(named(&id, "explicit"), control, explicit_first));
            let mut expected = vec!["control"; if kind == "Foreach" { 2 } else { 1 }];
            let place = if explicit_first { 0 } else { expected.len() };
            expected.insert(place, "explicit");
            assert_eq!(flow.run(json!({})).await.outputs(), expected, "{id}");
            assert!(flow.ids().contains(&&*id));
        }
    }
}

#[tokio::test]
async fn test_nested_explicit_id_is_reserved_before_parent_nodes_are_created() {
    let flow = Flow::of(json!([
        control(
            "If",
            Some("branch"),
            Value::Null,
            named("branch_eval", "nested")
        ),
        send("after"),
    ]));
    assert_eq!(flow.run(json!({})).await.outputs(), ["nested", "after"]);
    assert!(flow.ids().contains(&"branch_eval"));
}

#[tokio::test]
async fn test_generated_suffix_avoids_other_explicit_ids_and_goto_targets() {
    let flow = Flow::of(json!([
        send("first"),
        named("SendActivity_0_2", "suffix"),
        {"kind": "GotoAction", "actionId": "SendActivity_0"},
        named("SendActivity_0", "target"),
    ]));
    assert_eq!(
        flow.run(json!({})).await.outputs(),
        ["first", "suffix", "target"]
    );
    assert!(flow.ids().contains(&"SendActivity_0"));
    assert!(flow.ids().contains(&"SendActivity_0_2"));
}

#[tokio::test]
async fn test_noncolliding_generated_ids_are_unchanged() {
    let flow = Flow::of(json!([send("first"), send("second")]));
    let expected = ["_workflow_entry", "SendActivity_0", "SendActivity_1"];
    assert_eq!(flow.ids(), expected);
    assert_eq!(flow.run(json!({})).await.outputs(), ["first", "second"]);
}

#[test]
fn test_duplicate_explicit_action_ids_still_raise() {
    let actions = [named("same", "first"), named("same", "second")];
    let error = refused(&json!({"actions": actions}));
    assert!(error.to_string().contains("Duplicate action ID 'same'"));
}

#[test]
fn test_reserved_entry_action_id_still_raises() {
    let action = named("_workflow_entry", "reserved");
    let nested = json!({"kind": "If", "condition": true, "then": [action]});
    for action in [action, nested] {
        let error = refused(&json!({"actions": [action]}));
        assert!(error.to_string().contains("reserved for internal use"));
    }
}

#[tokio::test]
async fn test_loop_terminators_use_the_allocated_loop_node() {
    for (kind, prefix) in [("BreakLoop", "Break"), ("ContinueLoop", "Continue")] {
        let other = format!("{prefix}_2");
        let run = async |id: &str| {
            let actions = json!([
                {
                    "kind": "Foreach",
                    "id": "loop",
                    "source": [1, 2],
                    "actions": [send("inside"), {"kind": kind}],
                },
                named(id, "after"),
            ]);
            run(actions).await.outputs()
        };
        let normal = run("after").await;
        let rounds = if prefix == "Break" { 1 } else { 2 };
        assert_eq!(normal.len(), rounds + 1);
        assert_eq!(run("loop_next").await, normal);
        assert_eq!(run(&other).await, normal);
    }
}

#[tokio::test]
async fn test_noncolliding_control_structure_name_is_unchanged() {
    let cases = [
        (
            "If",
            vec!["If_0_eval", "If_0_SendActivity_1", "If_0_else_pass"],
        ),
        (
            "ConditionGroup",
            vec![
                "ConditionGroup_0_eval",
                "ConditionGroup_0_case0_SendActivity_1",
                "ConditionGroup_0_default",
            ],
        ),
        (
            "Foreach",
            vec![
                "Foreach_0_init",
                "SendActivity_1",
                "Foreach_0_next",
                "Foreach_0_exit",
            ],
        ),
    ];
    for (kind, inside) in cases {
        let id = format!("{kind}_0");
        let control = control(kind, None, json!([1]), send("inside"));
        let flow = Flow::of(json!([control, named(&id, "after")]));
        let mut expected = inside;
        expected.insert(0, "_workflow_entry");
        expected.push(&id);
        assert_eq!(flow.ids(), expected);
        assert_eq!(flow.run(json!({})).await.outputs(), ["inside", "after"]);
    }
}

#[tokio::test]
async fn test_authored_virtual_id_does_not_rename_an_ordinary_executor() {
    for kind in ["If", "ConditionGroup", "Foreach"] {
        for control_first in [false, true] {
            let id = if control_first {
                "SendActivity_2"
            } else {
                "SendActivity_0"
            };
            let child = if control_first {
                "SendActivity_1"
            } else {
                "SendActivity_2"
            };
            let suffixes = match kind {
                "If" => vec!["eval", "SendActivity", "else_pass"],
                "ConditionGroup" => vec!["eval", "case0_SendActivity", "default"],
                _ => vec!["init", "", "next", "exit"],
            };
            let number = child.rsplit_once('_').unwrap().1;
            let mut expected: BTreeSet<String> = suffixes
                .into_iter()
                .map(|suffix| match suffix {
                    "" => child.to_owned(),
                    name if name.ends_with("SendActivity") => format!("{id}_{name}_{number}"),
                    name => format!("{id}_{name}"),
                })
                .collect();
            expected.extend(["_workflow_entry".to_owned(), id.to_owned()]);
            let control = control(kind, Some(id), json!([1]), send("inside"));
            let flow = Flow::of(ordered(control, send("ordinary"), control_first));
            let ids: BTreeSet<String> = flow.ids().into_iter().map(str::to_owned).collect();
            assert_eq!(ids, expected);
            let expected = ordered("inside".into(), "ordinary".into(), control_first);
            assert_eq!(json!(flow.run(json!({})).await.outputs()), expected);
        }
    }
}

#[tokio::test]
async fn test_skipped_action_id_does_not_rename_an_ordinary_executor() {
    for kind in ["UnknownAction", "GotoAction"] {
        for skipped_first in [false, true] {
            let skipped = json!({"kind": kind, "id": "SendActivity_0", "actionId": ""});
            let flow = Flow::of(ordered(skipped, send("ordinary"), skipped_first));
            assert_eq!(flow.ids(), ["_workflow_entry", "SendActivity_0"]);
            assert_eq!(flow.run(json!({})).await.outputs(), ["ordinary"]);
        }
    }
}

#[test]
fn test_loop_terminators_outside_a_loop_still_raise() {
    for kind in ["BreakLoop", "ContinueLoop"] {
        let end = json!({"kind": kind, "id": "SendActivity_0"});
        let error = refused(&json!({"actions": [send("ordinary"), end]}));
        let expected = "can only be used inside a Foreach loop";
        assert!(error.to_string().contains(expected));
    }
}

#[tokio::test]
async fn test_nullable_inactive_if_branch_remains_supported() {
    let child = named("child", "inside");
    for null_then in [false, true] {
        let (then, otherwise) = if null_then {
            (Value::Null, json!([child]))
        } else {
            (json!([child]), Value::Null)
        };
        let flow = Flow::of(json!([{
            "kind": "If",
            "id": "branch",
            "condition": !null_then,
            "then": then,
            "else": otherwise,
        }]));
        let mut expected = BTreeSet::from(["_workflow_entry", "branch_eval", "child"]);
        if !null_then {
            expected.insert("branch_else_pass");
        }
        assert_eq!(flow.ids().into_iter().collect::<BTreeSet<_>>(), expected);
        assert_eq!(flow.run(json!({})).await.outputs(), ["inside"]);
    }
}
