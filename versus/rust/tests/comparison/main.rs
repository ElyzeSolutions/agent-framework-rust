//! The comparison with Python as a test. It needs no Python and no internet.
#![cfg(test)]

mod process;
mod rules;
mod secrets;

use std::path::{Path, PathBuf};

use versus_rust::judge::Judge;

/// The folder of the package `versus`.
fn versus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[test]
fn each_scenario_gives_what_python_gives_or_a_known_difference() {
    let verdict = Judge::open(&versus()).unwrap().check("").unwrap();
    assert!(
        verdict.faults.is_empty(),
        "{}\n{}\n`versus/README.md` says what to do.",
        verdict.table,
        verdict.faults.join("\n")
    );
    let total = verdict.table.total();
    assert_eq!(
        total.scenarios,
        total.equal + total.wanted + total.defect + total.missing
    );
    assert!(total.scenarios >= 150, "scenarios are lost: {total:?}");
}
