//! Tests that perhaps never run, and reports with problems. The report must not call them done.

use serde_json::Value;

use crate::Repository;
use crate::compare::{RESULTS, complete};

const FIRST: &str = "sample-kit/tests/test_loop.py::test_first";

fn report(ours: &Repository, results: &str, format: &str) -> (i32, String, String) {
    ours.write("results.txt", results);
    let results = ours.path().join("results.txt").display().to_string();
    ours.parity(&["report", "--complete", format, "--results", &results])
}

/// Replaces `test_first` and returns its state without results.
fn state_of(main: &str) -> String {
    let ours = complete();
    ours.write("crates/a/tests/sample_kit/test_loop.rs", main);
    ours.write(
        "crates/b/tests/sample_kit/main.rs",
        "mod test_loop { mod test_mcp_loop { #[test] fn test_runs() {} } }",
    );
    let output = ours.parity(&["report", "--list"]).1;
    let line = output.lines().find(|line| line.ends_with(FIRST));
    let word = line.and_then(|line| line.split(' ').next());
    word.unwrap_or("written").to_owned()
}

#[test]
fn a_condition_needs_a_result() {
    let test = "#[test] fn test_first() {}";
    let conditional = [
        "#[cfg(any())] #[test] fn test_first() {}",
        "#[cfg(feature = \"nope\")] #[test] fn test_first() {}",
        "#[cfg_attr(all(), ignore = \"x\")] #[test] fn test_first() {}",
        "#[cfg_attr(unix, cfg(windows))] #[test] fn test_first() {}",
        &format!("#![cfg(target_os = \"none\")] {test}"),
    ];
    for main in conditional {
        assert_eq!(state_of(main), "conditional", "{main}");
    }
    let never = "#[cfg(unix)] #[test] #[ignore = \"x\"] fn test_first() {}";
    assert_eq!(state_of(never), "open");
    let always = "#[cfg(test)] #[cfg_attr(unix, should_panic)] #[test] fn test_first() {}";
    assert_eq!(state_of(always), "written");
    assert_eq!(state_of(test), "written");

    let ours = complete();
    let main = "#[cfg(any())] mod test_loop;";
    ours.write("crates/a/tests/sample_kit/main.rs", main);
    let list = ours.parity(&["report", "--list"]).1;
    assert_eq!(list.matches("conditional sample-kit").count(), 2, "{list}");
    // The results show that both tests ran.
    assert_eq!(report(&ours, RESULTS, "--list").0, 0);
}

#[test]
fn an_ignored_test_counts_when_it_ran() {
    let ours = complete();
    let test = "#[test] #[ignore = \"needs a database\"] fn test_first() {} mod test_mcp_loop;";
    ours.write("crates/a/tests/sample_kit/test_loop.rs", test);
    let line = "test test_loop::test_first - should panic ... ok\n";
    let skipped = "test test_loop::test_first ... ignored, needs a database\n";
    let (code, list, _) = report(&ours, &RESULTS.replace(line, skipped), "--list");
    assert_eq!((code, list), (1, format!("open {FIRST}\n")));
    let (code, list, _) = report(&ours, RESULTS, "--list");
    assert_eq!((code, list.as_str()), (0, ""));
    // It counts as a failure when it failed.
    let failed = line.replace("ok", "FAILED");
    let (code, list, _) = report(&ours, &RESULTS.replace(line, &failed), "--list");
    assert_eq!((code, list), (1, format!("failed {FIRST}\n")));
}

#[test]
fn names_a_test_that_did_not_run() {
    let ours = complete();
    let results = RESULTS.replace("test test_loop::test_first - should panic ... ok\n", "");
    let (code, list, errors) = report(&ours, &results, "--list");
    assert_eq!((code, list), (1, format!("did not run {FIRST}\n")));
    assert!(errors.contains("1 tests are missing"), "{errors}");

    let json = report(&ours, &results, "--json").1;
    let json: Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(json["python"]["counts"]["did_not_run"], 1);
    let files = json["python"]["packages"][0]["files"].as_array();
    let file = files.expect("files").first().expect("a file");
    assert_eq!(file["did_not_run"][0], "tests/test_loop.py::test_first");

    let table = report(&ours, &results, "--markdown").1;
    assert!(table.contains("| failed | did not run |"), "{table}");
    let row = "| sample-kit | 4 | 1 | 1 | 2 | 0 | 0 | 1 | 0 | 1 |";
    assert!(table.contains(row), "{table}");
}

#[test]
fn is_not_complete_while_there_is_a_problem() {
    let ours = complete();
    let lists = "tests/test_loop.py::test_first\ntests/sub/test_loop.py::test_first\n";
    let catalog = "parity/catalog/python/sample-kit.txt";
    let old = ours.read(catalog);
    ours.write(
        catalog,
        &old.replace("tests/test_loop.py::test_first\n", lists),
    );
    let scope = ours.read("parity/scope.toml");
    let both = "in = [\"tests/test_loop.py\", \"tests/sub/test_loop.py\"]";
    let scope = scope.replace("in = [\"tests/test_loop.py\"]", both);
    ours.write("parity/scope.toml", &scope);

    let problem = "`sample_kit::test_loop::test_first` is the Rust name of";
    let (code, json, errors) = report(&ours, RESULTS, "--json");
    assert_eq!(code, 1);
    assert!(errors.starts_with("problems: 1, "), "{errors}");
    assert!(!errors.contains("not complete"), "{errors}");
    let json: Value = serde_json::from_str(&json).expect("JSON");
    let found = json["problems"][0].as_str().expect("a problem");
    assert!(found.starts_with(problem), "{found}");
    let markdown = report(&ours, RESULTS, "--markdown").1;
    assert!(markdown.contains(&format!("- {problem}")), "{markdown}");

    let ours = complete();
    let answers = "parity/dotnet/Sample.Tests.toml";
    let typo = ours.read(answers).replace("::test_runs", "::test_typo");
    ours.write(answers, &typo);
    let (code, _, errors) = report(&ours, RESULTS, "--list");
    assert_eq!(code, 1);
    assert!(errors.starts_with("problems: 1, "), "{errors}");
}
