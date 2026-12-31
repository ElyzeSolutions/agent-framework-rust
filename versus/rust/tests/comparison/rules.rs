//! The judge finds each difference that nobody explained, and each explanation that nobody needs.

use std::fs;

use tempfile::TempDir;
use versus_rust::judge::{Judge, Row};

use crate::versus;

const NAME: &str = "basics/one_tool";

/// A folder of `versus` with one scenario.
struct Folder(TempDir);

impl Folder {
    /// `change` makes another expected result.
    fn new(rules: &str, change: [&str; 2]) -> Self {
        let folder = Self(tempfile::tempdir().unwrap());
        let real = |kind: &str| {
            let path = versus().join(kind).join(NAME).with_extension("json");
            fs::read_to_string(path).unwrap()
        };
        let [old, new] = change;
        let expected = real("expected");
        assert!(expected.contains(old));
        folder.write(&format!("scenarios/{NAME}.json"), &real("scenarios"));
        folder.write(
            &format!("expected/{NAME}.json"),
            &expected.replace(old, new),
        );
        let real = fs::read_to_string(versus().join("rust/rules.toml")).unwrap();
        let general = real.split("\n[[scenario]]").next().unwrap();
        folder.write("rust/rules.toml", &format!("{general}\n{rules}"));
        fs::create_dir_all(folder.0.path().join("rust/differences")).unwrap();
        folder
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn judge(&self) -> Judge {
        Judge::open(self.0.path()).unwrap()
    }

    fn faults(&self) -> Vec<String> {
        // With a filter, because this folder does not need all the rules.
        self.judge().check(NAME).unwrap().faults
    }
}

const SAME: [&str; 2] = ["Bern", "Bern"];
/// The tool gave another text in "Python".
const OTHER: [&str; 2] = ["Sunny, 21 degrees", "Rain"];
const ENTRY: &str = r#"
[[scenario]]
names = ["basics/one_tool"]
group = "wanted"
reason = "a test"
"#;

#[test]
fn an_accepted_difference_with_a_reason_has_no_fault() {
    let folder = Folder::new(ENTRY, OTHER);
    folder.judge().accept(NAME).unwrap();
    let verdict = folder.judge().check(NAME).unwrap();
    assert_eq!(verdict.faults, Vec::<String>::new());
    let row = Row {
        scenarios: 1,
        wanted: 1,
        ..Row::default()
    };
    assert_eq!(verdict.table.total(), row);
}

#[test]
fn a_new_difference_is_a_fault() {
    let faults = Folder::new(ENTRY, OTHER).faults();
    assert!(!faults.is_empty());
    assert!(
        faults
            .iter()
            .all(|fault| fault.starts_with("basics/one_tool: new: ")),
        "{faults:?}"
    );
    assert!(faults.iter().any(|fault| fault.contains("Rain")));
}

#[test]
fn a_difference_that_went_away_is_a_fault() {
    let folder = Folder::new(ENTRY, OTHER);
    folder.judge().accept(NAME).unwrap();
    let path = format!("rust/differences/{NAME}.txt");
    let accepted = fs::read_to_string(folder.0.path().join(&path)).unwrap();
    folder.write(
        &path,
        &format!("{accepted}whole.turns[0].old: expected 1, got 2\n"),
    );
    assert_eq!(
        folder.faults(),
        ["basics/one_tool: gone: whole.turns[0].old: expected 1, got 2"]
    );
}

#[test]
fn an_accepted_difference_needs_a_reason() {
    let other = ENTRY.replace("one_tool", "other");
    let folder = Folder::new(&other, OTHER);
    folder.judge().accept(NAME).unwrap();
    assert_eq!(
        folder.faults(),
        ["basics/one_tool: rules.toml has no reason for it"]
    );
}

#[test]
fn an_entry_for_a_scenario_that_is_the_same_is_a_fault() {
    let faults = Folder::new(ENTRY, SAME).faults();
    assert_eq!(faults.len(), 1);
    assert!(faults[0].contains("it is the same as Python now"));
    let missing = ENTRY.replace("wanted", "missing");
    let faults = Folder::new(&missing, SAME).faults();
    assert!(faults[0].contains("it is no longer missing"));
}

#[test]
fn a_rule_that_nobody_needs_is_a_fault() {
    // Python and this framework have the same model name, so this rule explains nothing.
    let rule = r#"
[[rule]]
paths = ["turns[*].*.model"]
python = '"a"'
rust = '"b"'
reason = "a test"
"#;
    let folder = Folder::new(&format!("{rule}{ENTRY}"), OTHER);
    folder.judge().accept("").unwrap();
    let faults = folder.judge().check("").unwrap().faults;
    let of_the_test = faults.iter().filter(|fault| fault.contains(".model"));
    assert_eq!(of_the_test.count(), 1, "{faults:?}");
}

#[test]
fn a_star_in_a_place_stands_for_one_part_only() {
    let rule = |path: &str| {
        format!(
            "[[rule]]\npaths = [\"{path}\"]\npython = '\"Rain\"'\nrust = '\"Sunny*\"'\nreason = \"a test\"\n{ENTRY}"
        )
    };
    let left = |path: &str| {
        let folder = Folder::new(&rule(path), OTHER);
        folder.judge().accept(NAME).unwrap();
        let path = folder.0.path().join(format!("rust/differences/{NAME}.txt"));
        fs::read_to_string(path).unwrap().lines().count()
    };
    let all = left("nowhere");
    assert_eq!(left("turns[*].*.result"), all);
    assert!(left("turns[*].response.messages[*].contents[*].result") < all);
}

#[test]
fn a_rule_without_a_reason_or_with_a_wrong_pattern_does_not_load() {
    for (old, new) in [("a test", " "), ("names", "name"), ("wanted", "good")] {
        let folder = Folder::new(&ENTRY.replace(old, new), SAME);
        assert!(Judge::open(folder.0.path()).is_err(), "{new}");
    }
    let folder = Folder::new(&format!("{ENTRY}{ENTRY}"), SAME);
    let error = Judge::open(folder.0.path()).unwrap_err();
    assert!(error.contains("two times"), "{error}");
}
