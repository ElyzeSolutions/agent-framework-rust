//! What a newer version of Microsoft brings.

use crate::Repository;
use crate::catalog::{git, sources, upstream};

const MORE: &str = "\ndef test_brand_new(): pass\n";

/// Our lists for the first version.
fn ours(upstream: &Repository, revision: &str, tag: &str) -> Repository {
    let ours = Repository::new();
    let sources =
        sources(upstream.path(), revision).replace("tag = \"v1\"", &format!("tag = \"{tag}\""));
    ours.write("parity/sources.toml", &sources);
    assert_eq!(ours.parity(&["fetch"]).0, 0);
    assert_eq!(ours.parity(&["catalog"]).0, 0);
    ours
}

/// A second version: one test more, one test less, and a new package.
fn change(upstream: &Repository) -> String {
    let file = "python/packages/sample-kit/tests/sample/test_loop.py";
    let text = upstream
        .read(file)
        .replace("def test_first(", "def test_other(");
    upstream.write(file, &(text + MORE));
    upstream.write(
        "python/packages/next-kit/tests/test_a.py",
        "def test_a(): pass\n",
    );
    git(upstream.path(), &["add", "."]);
    git(upstream.path(), &["commit", "--quiet", "-m", "second"]);
    git(upstream.path(), &["rev-parse", "HEAD"])
        .trim()
        .to_owned()
}

#[test]
fn says_that_nothing_is_new() {
    let (upstream, revision) = upstream();
    git(upstream.path(), &["tag", "v2b1"]);
    git(upstream.path(), &["tag", "other-3"]);
    let ours = ours(&upstream, &revision, "v1");
    let (code, output, errors) = ours.parity(&["news"]);
    assert_eq!((code, errors.as_str()), (0, ""));
    assert_eq!(
        output,
        "- `python`: `v1` is the newest version.\n- `dotnet`: `v1` is the newest version.\n"
    );
}

#[test]
fn lists_the_tests_of_a_newer_tag() {
    let (upstream, revision) = upstream();
    let ours = ours(&upstream, &revision, "v1");
    let second = change(&upstream);
    // `v10` is newer than `v9`, and a tag with a message names its commit.
    git(upstream.path(), &["tag", "v9", &revision]);
    git(upstream.path(), &["tag", "-a", "-m", "ten", "v10"]);

    let (code, output, errors) = ours.parity(&["news"]);
    assert_eq!((code, errors.as_str()), (1, ""));
    let expected = format!(
        "\n## `python`: from `v1` to `v10`\n\nThe new revision is `{second}`.\n\n\
         - **`sample-kit`**: 2 new, 1 gone\n\
         \x20 - new: `tests/sample/test_loop.py::test_brand_new`\n\
         \x20 - new: `tests/sample/test_loop.py::test_other`\n\
         \x20 - gone: `tests/sample/test_loop.py::test_first`\n\
         - **`next-kit`** is a new folder.\n\
         \n## `dotnet`: from `v1` to `v10`\n\nThe new revision is `{second}`.\n\n\
         The tests did not change.\n"
    );
    assert_eq!(output, expected);
    // The clone for the comparison stays as it is.
    assert_eq!(ours.parity(&["catalog", "--check"]).0, 0);
}

#[test]
fn a_branch_is_news_only_when_its_tests_change() {
    let (upstream, revision) = upstream();
    git(upstream.path(), &["branch", "-M", "work"]);
    let ours = ours(&upstream, &revision, "work");
    let empty = ["commit", "--quiet", "--allow-empty", "-m", "more"];
    git(upstream.path(), &empty);
    let (code, output, errors) = ours.parity(&["news"]);
    assert_eq!((code, errors.as_str()), (0, ""));
    assert!(
        output.contains("`work` moved, its tests did not change"),
        "{output}"
    );

    change(&upstream);
    let (code, output, _) = ours.parity(&["news"]);
    assert_eq!(code, 1);
    assert!(output.contains("from `work` to `work`"), "{output}");
    assert!(output.contains("`dotnet`: `work` moved"), "{output}");
}
