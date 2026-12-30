//! The saved files fit together.

use std::collections::BTreeSet;

use crate::store;

#[test]
fn each_scenario_has_a_result_for_each_of_its_modes() {
    let store = store();
    let scenarios = store.scenarios("").unwrap();
    assert!(!scenarios.is_empty());
    for scenario in &scenarios {
        let expected = store.expected(&scenario.name).unwrap();
        let saved: BTreeSet<&str> = expected.keys().map(String::as_str).collect();
        let planned = scenario.scenario.modes.iter().map(|mode| mode.name());
        assert_eq!(saved, planned.collect(), "{}", scenario.name);
    }
    assert_eq!(store.orphans().unwrap(), Vec::<String>::new());
}
