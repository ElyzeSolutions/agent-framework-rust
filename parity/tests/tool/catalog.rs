//! From a repository of Microsoft to the lists in `catalog/`.

use std::path::Path;
use std::process::Command;

use crate::Repository;

const PYTHON: &str = "\
tests/sample/test_loop.py::test_first
tests/sample/test_loop.py::TestHTTPLoop::test_runs
tests/sample/test_loop.py::TestHTTPLoop::TestInner::test_deep
tests/sample/test_loop.py::test_in_condition
tests/sample/test_loop.py::TestChild::test_replaced
tests/sample/test_loop.py::OddTests::test_unittest
tests/sample/test_loop.py::test_twice
tests/sample/test_loop.py::TestChild::test_inherited
tests/sample/test_loop.py::OddChild::test_unittest
";

const DOTNET: &str = "\
Agents/LoopTests.cs::LoopTests::Runs_Once
Agents/LoopTests.cs::LoopTests::UsesHTTPClientAsync
Agents/LoopTests.cs::LoopTests::OnlyNew
Agents/LoopTests.cs::LoopTests::OnlyOld
Agents/LoopTests.cs::LoopTests::ReturnsTuples
Agents/LoopTests.cs::LoopTests::ReturnsTuple
Agents/LoopTests.cs::LoopTests::Inner::Deep
";

pub fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(arguments)
        .output()
        .expect("git starts");
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

/// Puts the files of `tests/upstream` into a repository with a tag.
pub fn upstream() -> (Repository, String) {
    let repository = upstream_files();
    let revision = commit(&repository);
    (repository, revision)
}

fn commit(repository: &Repository) -> String {
    git(repository.path(), &["init", "--quiet"]);
    git(repository.path(), &["add", "."]);
    git(repository.path(), &["commit", "--quiet", "-m", "first"]);
    git(repository.path(), &["tag", "v1"]);
    let revision = git(repository.path(), &["rev-parse", "HEAD"]);
    revision.trim().to_owned()
}

fn upstream_files() -> Repository {
    let repository = Repository::new();
    let python = "python/packages/sample-kit/tests/sample";
    let loop_tests =
        include_str!("../upstream/python/packages/sample-kit/tests/sample/test_loop.py");
    let helpers = include_str!("../upstream/python/packages/sample-kit/tests/sample/helpers.py");
    let csharp = include_str!("../upstream/dotnet/Sample.Tests/Agents/LoopTests.cs");
    repository.write(&format!("{python}/test_loop.py"), loop_tests);
    repository.write(&format!("{python}/helpers.py"), helpers);
    let windows = format!(
        "\u{feff}{}",
        csharp.replace("\r\n", "\n").replace('\n', "\r\n")
    );
    repository.write("dotnet/Sample.Tests/Agents/LoopTests.cs", &windows);
    repository
}

pub fn sources(repository: &Path, revision: &str) -> String {
    let path = repository.display().to_string().replace('\\', "/");
    let url = format!("file:///{}", path.trim_start_matches('/'));
    let source = |name: &str, folder: &str, package: &str| {
        format!(
            "[[source]]\nname = \"{name}\"\nlanguage = \"{name}\"\nrepository = \"{url}\"\n\
             tag = \"v1\"\nrevision = \"{revision}\"\nlicense = \"MIT\"\nfolder = \"{folder}\"\n\
             packages = [\"{package}\"]\n"
        )
    };
    let python = source("python", "python/packages", "sample-kit");
    python + &source("dotnet", "dotnet", "Sample.Tests")
}

#[test]
fn fetches_the_sources_and_lists_their_tests() {
    let (upstream, revision) = upstream();
    let ours = Repository::new();
    ours.write("parity/sources.toml", &sources(upstream.path(), &revision));

    let (code, _, errors) = ours.parity(&["catalog"]);
    assert_eq!(code, 2);
    assert!(errors.contains("run `parity fetch`"), "{errors}");

    let (code, _, errors) = ours.parity(&["fetch"]);
    assert_eq!((code, errors.as_str()), (0, ""));
    let (code, output, _) = ours.parity(&["catalog"]);
    assert_eq!(code, 0);
    assert!(
        output.contains("9 catalog/python/sample-kit.txt"),
        "{output}"
    );
    assert_eq!(ours.read("parity/catalog/python/sample-kit.txt"), PYTHON);
    assert_eq!(ours.read("parity/catalog/dotnet/Sample.Tests.txt"), DOTNET);
    assert_eq!(ours.parity(&["catalog", "--check"]).0, 0);

    ours.write("parity/catalog/python/sample-kit.txt", "old\n");
    ours.write("parity/catalog/python/gone.txt", "");
    let (code, output, _) = ours.parity(&["catalog", "--check"]);
    assert_eq!(code, 1);
    assert!(
        output.contains("sample-kit.txt is not up to date"),
        "{output}"
    );
    assert!(
        output.contains("gone.txt belongs to no package"),
        "{output}"
    );
}

#[test]
fn accepts_only_a_clone_with_the_right_revision() {
    let (upstream, revision) = upstream();
    let ours = Repository::new();
    ours.write("parity/sources.toml", &sources(upstream.path(), &revision));
    let python = format!("python={}", upstream.path().display());
    let dotnet = format!("dotnet={}", upstream.path().display());
    let given = ["catalog", "--source", &python, "--source", &dotnet];
    assert_eq!(ours.parity(&given).0, 0);

    git(
        upstream.path(),
        &["commit", "--quiet", "--allow-empty", "-m", "second"],
    );
    let (code, _, errors) = ours.parity(&given);
    assert_eq!(code, 2);
    assert!(
        errors.contains(&format!("expected revision {revision}")),
        "{errors}"
    );
}

#[test]
fn accepts_only_a_clone_without_changes() {
    let (upstream, revision) = upstream();
    let ours = Repository::new();
    ours.write("parity/sources.toml", &sources(upstream.path(), &revision));
    assert_eq!(ours.parity(&["fetch"]).0, 0);
    let test_loop = ".cache/upstream/python/python/packages/sample-kit/tests/sample/test_loop.py";
    ours.write(test_loop, "def test_only(): pass");
    let (code, _, errors) = ours.parity(&["catalog"]);
    assert_eq!(code, 2);
    assert!(errors.contains("the clone has 1 changed files"), "{errors}");
    assert!(errors.contains("test_loop.py"), "{errors}");

    assert_eq!(ours.parity(&["fetch"]).0, 0);
    assert_eq!(ours.parity(&["catalog"]).0, 0);
}

const DOUBTS: &str = "\
from helpers import TestForeign, helper as test_renamed

class TestOther(TestForeign):
    def test_own(self): pass

class Odd(Foreign):
    test_not_reported = 1
    def test_odd(self): pass

test_alias = test_renamed
";

#[test]
fn asks_when_it_cannot_tell_what_is_a_test() {
    let upstream = upstream_files();
    let python = "python/packages/sample-kit/tests/sample/test_doubts.py";
    upstream.write(python, DOUBTS);
    let csharp = "class A { [FactIfConfigured] public void Third() { } }";
    upstream.write("dotnet/Sample.Tests/A.cs", csharp);
    let revision = commit(&upstream);
    let ours = Repository::new();
    let sources = sources(upstream.path(), &revision);
    ours.write("parity/sources.toml", &sources);
    assert_eq!(ours.parity(&["fetch"]).0, 0);

    let decide = |package: &str, names: &[&str]| {
        let names: Vec<String> = names
            .iter()
            .map(|name| format!("{package}/{name}"))
            .collect();
        let entry = format!("[[source.not_tests]]\nreason = \"a\"\nnames = {names:?}\n");
        let packages = format!("packages = [\"{package}\"]\n");
        sources.replace(&packages, &format!("{packages}{entry}"))
    };
    let doubts = [
        "tests/sample/test_doubts.py::TestOther",
        "tests/sample/test_doubts.py::Odd",
        "tests/sample/test_doubts.py::TestForeign",
        "tests/sample/test_doubts.py::test_renamed",
        "tests/sample/test_doubts.py::test_alias",
    ];
    let (code, _, errors) = ours.parity(&["catalog"]);
    assert_eq!(code, 2);
    for name in doubts {
        let message = format!("cannot tell if `sample-kit/{name}` is a test");
        assert!(errors.contains(&message), "{name}\n{errors}");
    }
    assert_eq!(errors.lines().count(), doubts.len(), "{errors}");

    ours.write("parity/sources.toml", &decide("sample-kit", &doubts));
    let (code, _, errors) = ours.parity(&["catalog"]);
    assert_eq!(code, 2);
    let message =
        "`Sample.Tests/A.cs::A::Third` is a test: it has the attribute `FactIfConfigured`";
    assert!(errors.contains(message), "{errors}");

    let gone = [&doubts[..], &["tests/sample/test_doubts.py::test_gone"]].concat();
    ours.write("parity/sources.toml", &decide("sample-kit", &gone));
    let errors = ours.parity(&["catalog"]).2;
    let message = "there is no `sample-kit/tests/sample/test_doubts.py::test_gone`";
    assert!(errors.contains(message), "{errors}");
}

#[test]
fn does_not_accept_a_package_without_tests() {
    let upstream = upstream_files();
    let empty = "class A { }";
    upstream.write("dotnet/Sample.Tests/Agents/LoopTests.cs", empty);
    let revision = commit(&upstream);
    let ours = Repository::new();
    ours.write("parity/sources.toml", &sources(upstream.path(), &revision));
    assert_eq!(ours.parity(&["fetch"]).0, 0);
    let (code, _, errors) = ours.parity(&["catalog"]);
    assert_eq!(code, 2);
    assert!(errors.contains("no tests found in"), "{errors}");
}
