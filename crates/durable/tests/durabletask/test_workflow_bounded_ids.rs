use std::collections::BTreeSet;

use agent_framework_durable::names::{check_instance_id, child_instance_id};

const VECTORS: [(&str, &str, u64, &str); 5] = [
    (
        "root",
        "child",
        0,
        "dafxsw_v1_530d1d0c46964f652725aaddecffc73327b1c7d5fd72c7d8fb9ca520a76b1ca1",
    ),
    (
        "a::b",
        "c",
        0,
        "dafxsw_v1_e5f4227feaab43d029d6f60e12f1c61dd4b35aa91e5cbeabaf42c7043230784d",
    ),
    (
        "a",
        "b::c",
        0,
        "dafxsw_v1_5bd174427b79fa51e5b3c10f4a6a690bc3ee9e5e428c006480b025a195ca974a",
    ),
    (
        "ROOT",
        "review",
        12,
        "dafxsw_v1_8d81eadbd0c44a5f607c6255211f4d4e58fad5bd3bba767d90c3861661b90292",
    ),
    (
        "root",
        "世界",
        7,
        "dafxsw_v1_6ecef511d82bb0acb909562db296ad85106a3e09c8a26d462326f404b72bec3e",
    ),
];

#[test]
fn test_literal_cross_language_vectors() {
    for (parent, executor, ordinal, expected) in VECTORS {
        assert_eq!(
            child_instance_id(parent, executor, ordinal).unwrap(),
            expected
        );
        assert_eq!(expected.len(), 74);
        check_instance_id(expected).unwrap();
    }
}

#[test]
fn test_component_boundaries_case_and_unicode_are_not_normalized() {
    let parts = [
        ("a::b", "c", 0),
        ("a", "b::c", 0),
        ("root", "child", 0),
        ("Root", "child", 0),
        ("root", "Child", 0),
        ("root", "child", 1),
        ("root", "é", 0),
        ("root", "e\u{301}", 0),
    ];
    let ids: BTreeSet<_> = parts
        .iter()
        .map(|(p, e, n)| child_instance_id(p, e, *n).unwrap())
        .collect();
    assert_eq!(ids.len(), parts.len());
}

#[test]
fn test_long_names_and_deep_children_do_not_grow_physical_ids() {
    let mut parent = "r".repeat(100);
    let executor = "世界::".repeat(32);
    let mut seen = BTreeSet::new();
    for ordinal in 0..200 {
        let child = child_instance_id(&parent, &executor, ordinal).unwrap();
        assert_eq!(child.len(), 74);
        check_instance_id(&child).unwrap();
        assert!(seen.insert(child.clone()));
        parent = child;
    }
}

#[test]
fn test_invalid_parent_rejected() {
    assert!(child_instance_id("", "child", 0).is_err());
}

#[test]
fn test_invalid_executor_rejected() {
    for executor in ["", "bad~id", &"x".repeat(129)] {
        assert!(
            child_instance_id("root", executor, 0).is_err(),
            "{executor}"
        );
    }
}
