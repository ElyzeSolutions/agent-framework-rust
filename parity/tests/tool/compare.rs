//! From the lists, our answers and our Rust tests to the report.

use serde_json::Value;

use crate::Repository;

const SOURCES: &str = r#"
[[source]]
name = "python"
language = "python"
repository = ""
tag = ""
revision = ""
license = "MIT"
folder = ""
packages = ["sample-kit"]

[[source]]
name = "dotnet"
language = "dotnet"
repository = ""
tag = ""
revision = ""
license = "MIT"
folder = ""
packages = ["Sample.Tests"]
"#;

const PYTHON: &str = "\
tests/test_loop.py::test_first
tests/test_loop.py::TestMCPLoop::test_runs
tests/test_loop.py::TestMCPLoop::test_pickle
tests/test_graph.py::test_graph
";

const DOTNET: &str = "\
LoopTests.cs::LoopTests::Runs_Once
LoopTests.cs::LoopTests::OnlyHereAsync
LoopTests.cs::LoopTests::ThrowsOnNull
VectorTests.cs::VectorTests::Finds
";

const SCOPE: &str = r#"
[sample-kit]
in = ["tests/test_loop.py"]

[[sample-kit.out]]
reason = "Graphs come later."
files = ["tests/test_graph.py"]
"#;

const EXCLUSIONS: &str = r#"
[[exclude]]
reason = "Pickle is a Python format."
tests = ["sample-kit/tests/test_loop.py::TestMCPLoop::test_pickle"]
"#;

const ANSWERS: &str = r#"
new = ["LoopTests.cs::LoopTests::OnlyHereAsync"]

[same]
"LoopTests.cs::LoopTests::Runs_Once" = "sample-kit/tests/test_loop.py::TestMCPLoop::test_runs"

[[skip]]
reason = "Rust has no null."
tests = ["LoopTests.cs::LoopTests::ThrowsOnNull"]

[[skip]]
reason = "Vector stores come later."
files = ["VectorTests.cs"]
"#;

/// A repository where each test of Microsoft has a Rust test or a reason.
pub fn complete() -> Repository {
    let ours = Repository::new();
    ours.write("parity/sources.toml", SOURCES);
    ours.write("parity/scope.toml", SCOPE);
    ours.write("parity/catalog/python/sample-kit.txt", PYTHON);
    ours.write("parity/catalog/dotnet/Sample.Tests.txt", DOTNET);
    ours.write("parity/exclusions/python/test_loop.toml", EXCLUSIONS);
    ours.write("parity/dotnet/Sample.Tests.toml", ANSWERS);
    ours.write("crates/a/tests/sample_kit/main.rs", "mod test_loop;");
    ours.write(
        "crates/a/tests/sample_kit/test_loop.rs",
        "#[test]\nfn test_first() {}\nmod test_mcp_loop;\nfn helper() {}",
    );
    ours.write(
        "crates/a/tests/sample_kit/test_loop/test_mcp_loop.rs",
        "#[tokio::test(flavor = \"multi_thread\")]\nasync fn test_runs() {}",
    );
    ours.write(
        "crates/b/tests/dotnet/main.rs",
        "mod loop_tests { #[test] #[cfg_attr(windows, ignore = \"no pipes\")] fn only_here_async() {} }",
    );
    // Our own tests live in other targets. The tool does not read them.
    ours.write("crates/b/tests/own.rs", "#[test] fn anything() {}");
    ours
}

pub const RESULTS: &str = "\
\u{1b}[1m\u{1b}[32m     Running\u{1b}[0m unittests src/lib.rs (target/debug/deps/a-1f)
test test_loop::test_first ... FAILED
     Running tests/sample_kit/main.rs (target/debug/deps/sample_kit-2f)
test test_loop::test_first - should panic ... ok
test test_loop::test_mcp_loop::test_runs ... ok
     Running tests\\dotnet\\main.rs (target\\debug\\deps\\dotnet-3f.exe)
test loop_tests::only_here_async ... ok
   Doc-tests a
";

#[test]
fn accepts_a_complete_port() {
    let ours = complete();
    let (code, output, _) = ours.parity(&["check"]);
    assert_eq!((code, output.as_str()), (0, "no problems\n"));

    ours.write("results.txt", RESULTS);
    let results = ours.path().join("results.txt").display().to_string();
    let command = ["report", "--complete", "--json", "--results", &results];
    let (code, output, errors) = ours.parity(&command);
    assert_eq!((code, errors.as_str()), (0, ""));
    let report: Value = serde_json::from_str(&output).expect("JSON");
    let counts = |language: &str, names: &[&str]| -> Vec<u64> {
        let number = |name: &&str| {
            report[language]["counts"][*name]
                .as_u64()
                .expect("a number")
        };
        names.iter().map(number).collect()
    };
    let python = [
        "total",
        "out_of_scope",
        "excluded",
        "written",
        "open",
        "passed",
        "failed",
    ];
    assert_eq!(counts("python", &python), [4, 1, 1, 2, 0, 2, 0]);
    let dotnet = [
        "total",
        "same",
        "excluded",
        "written",
        "open",
        "unanswered",
        "passed",
    ];
    assert_eq!(counts("dotnet", &dotnet), [4, 1, 2, 1, 0, 0, 1]);
}

#[test]
fn is_not_complete_while_a_test_is_open_fails_or_does_not_run() {
    let ours = complete();
    let (code, _, errors) = ours.parity(&["report", "--complete"]);
    assert_eq!(code, 2);
    assert!(errors.contains("--complete needs --results"), "{errors}");

    let failed = RESULTS
        .replace("test_runs ... ok", "test_runs ... FAILED")
        .replace(
            "only_here_async ... ok",
            "only_here_async ... ignored, no pipes",
        );
    ours.write("results.txt", &failed);
    let results = ours.path().join("results.txt").display().to_string();
    let (code, output, errors) =
        ours.parity(&["report", "--complete", "--list", "--results", &results]);
    assert_eq!(code, 1);
    assert_eq!(
        output,
        "failed sample-kit/tests/test_loop.py::TestMCPLoop::test_runs\n\
         conditional Sample.Tests/LoopTests.cs::LoopTests::OnlyHereAsync\n"
    );
    assert!(errors.contains("2 tests are missing"), "{errors}");

    let ignored = "#[test]\n#[ignore = \"slow\"]\nfn test_runs() {}";
    ours.write(
        "crates/a/tests/sample_kit/test_loop/test_mcp_loop.rs",
        ignored,
    );
    ours.write("parity/dotnet/Sample.Tests.toml", "");
    let (code, table, _) = ours.parity(&["report"]);
    assert_eq!(code, 0);
    let row = |name: &str| {
        let line = table.lines().find(|line| line.starts_with(name));
        line.expect("the row")
            .split_whitespace()
            .skip(1)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        row("sample-kit/tests/test_loop.py"),
        ["3", "0", "1", "1", "0", "1"]
    );
    assert_eq!(
        row("Sample.Tests/LoopTests.cs"),
        ["3", "0", "0", "0", "0", "0", "3"]
    );
    let (_, markdown, _) = ours.parity(&["report", "--markdown"]);
    assert!(
        markdown.contains("| sample-kit | 4 | 1 | 1 | 1 | 0 | 1 |"),
        "{markdown}"
    );

    ours.write("results.txt", "test test_loop::test_first ... ok\n");
    let (code, _, errors) = ours.parity(&["report", "--results", &results]);
    assert_eq!(code, 2);
    assert!(errors.contains("save both outputs"), "{errors}");
}

/// Breaks one file of the complete port and expects one problem.
#[track_caller]
fn expect_problem(file: &str, text: &str, problem: &str) {
    let ours = complete();
    ours.write(file, text);
    let (code, output, errors) = ours.parity(&["check"]);
    assert_eq!((code, errors.as_str()), (1, ""), "{output}");
    assert!(
        output.contains(problem),
        "expected {problem}\nfound {output}"
    );
    assert!(output.ends_with("problems: 1\n"), "{output}");
}

#[test]
fn finds_mistakes_in_rust_tests() {
    let main = "crates/b/tests/sample_kit/main.rs";
    let inline = |test: &str| format!("mod test_loop {{ {test} }}");
    expect_problem(
        main,
        &inline("#[test] fn test_other() {}"),
        "matches no test of Microsoft",
    );
    expect_problem(
        main,
        &inline("#[test] #[ignore] fn test_first() {}"),
        "ignored without a reason",
    );
    expect_problem(main, "mod test_loop;", "no file for `mod test_loop`");
    expect_problem(
        main,
        "mod test_graph { #[test] fn test_graph() {} }",
        "puts its file outside",
    );
    let excluded = inline("mod test_mcp_loop { #[test] fn test_pickle() {} }");
    expect_problem(main, &excluded, "a file says that it does not apply");
    let lost = "crates/a/tests/sample_kit/test_lost.rs";
    expect_problem(lost, "", "no `mod` line names this file");
    expect_problem(
        "crates/c/tests/sample_kit/test_loop.rs",
        "#[test] fn test_first() {}",
        "test_loop.rs: cargo needs a main.rs",
    );
    expect_problem(
        "crates/c/tests/sample-kit/main.rs",
        "",
        "crates/c/tests/sample-kit: use the name `sample_kit`",
    );
    let same = "mod loop_tests { #[test] fn runs_once() {} }";
    expect_problem("crates/a/tests/dotnet/main.rs", same, "names a Python test");
}

#[test]
fn finds_mistakes_in_our_lists() {
    let exclusions = "parity/exclusions/python/more.toml";
    let exclude = |test: &str, reason: &str| {
        format!("[[exclude]]\nreason = \"{reason}\"\ntests = [\"sample-kit/tests/{test}\"]\n")
    };
    expect_problem(
        exclusions,
        &exclude("test_loop.py::test_x", "a"),
        "is not a test of Microsoft",
    );
    expect_problem(
        exclusions,
        &exclude("test_graph.py::test_graph", "a"),
        "already out of scope",
    );
    expect_problem(
        exclusions,
        "[[exclude]]\nreason = \" \"\ntests = []",
        "has no reason",
    );

    let catalog = "parity/catalog/python/sample-kit.txt";
    let new_file = format!("{PYTHON}tests/test_new.py::test_new\n");
    expect_problem(
        catalog,
        &new_file,
        "`sample-kit/tests/test_new.py` is missing",
    );
    let same_name = format!("{PYTHON}tests/test_graph.py::test_Graph\n");
    expect_problem(
        catalog,
        &same_name,
        "`sample_kit::test_graph::test_graph` is the Rust name of",
    );

    let answers = "parity/dotnet/Sample.Tests.toml";
    let pickle = ANSWERS.replace("::test_runs", "::test_pickle");
    expect_problem(answers, &pickle, "has no Rust test, choose another answer");
    let twice = ANSWERS.replace("VectorTests.cs", "LoopTests.cs");
    let ours = complete();
    ours.write(answers, &twice);
    assert!(ours.parity(&["check"]).1.contains("has two answers"));
}

#[test]
fn a_large_file_can_have_topic_modules() {
    let ours = complete();
    let one =
        "mod starts { #[test] fn test_first() {} mod test_mcp_loop { #[test] fn test_runs() {} } }";
    ours.write("crates/a/tests/sample_kit/main.rs", "mod test_loop;");
    ours.write("crates/a/tests/sample_kit/test_loop.rs", one);
    std::fs::remove_dir_all(ours.path().join("crates/a/tests/sample_kit/test_loop"))
        .expect("a folder");
    assert_eq!(ours.parity(&["check"]).1, "no problems\n");
    let results = RESULTS.replace("test test_loop::test", "test test_loop::starts::test");
    ours.write("results.txt", &results);
    let results = ours.path().join("results.txt").display().to_string();
    let (code, _, errors) = ours.parity(&["report", "--complete", "--results", &results]);
    assert_eq!((code, errors.as_str()), (0, ""));

    let two = format!("{one} mod ends {{ #[test] fn test_first() {{}} }}");
    ours.write("crates/a/tests/sample_kit/test_loop.rs", &two);
    let output = ours.parity(&["check"]).1;
    assert!(
        output.starts_with("`sample_kit::test_loop::test_first` is written twice"),
        "{output}"
    );
}
