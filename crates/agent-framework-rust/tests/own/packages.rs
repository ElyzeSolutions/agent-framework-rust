//! Each package can be published, and the front package has a feature for each part.

use std::fs;
use std::path::{Path, PathBuf};

/// The packages that are inside of others. A program does not choose them.
const INNER: [&str; 11] = [
    "agent",
    "agent-framework-rust",
    "aws",
    "core",
    "engine",
    "program",
    "sql",
    "telemetry",
    "transcript",
    "transport",
    "types",
];

/// The crates that do not go to crates.io, and why. A new crate is public until it is here.
const PRIVATE: [(&str, &str); 1] = [("testkit", "Only the tests of this repository use it.")];

struct Package {
    folder: PathBuf,
    /// The name of the folder, written as in the name of a package.
    short_name: String,
    manifest: String,
}

impl Package {
    fn is_private(&self) -> bool {
        PRIVATE.iter().any(|(name, _)| *name == self.short_name)
    }
}

/// All packages in `crates` that go to crates.io.
fn packages() -> Vec<Package> {
    all_packages()
        .into_iter()
        .filter(|package| !package.is_private())
        .collect()
}

fn all_packages() -> Vec<Package> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let folders = fs::read_dir(crates).unwrap().map(|entry| entry.unwrap());
    let found = folders.filter_map(|entry| {
        let manifest = fs::read_to_string(entry.path().join("Cargo.toml")).ok()?;
        let short_name = entry.file_name().to_str()?.replace('_', "-");
        Some(Package {
            folder: entry.path(),
            short_name,
            manifest,
        })
    });
    found.collect()
}

#[test]
fn only_a_crate_with_a_reason_stays_private() {
    let packages = all_packages();
    for package in &packages {
        let is_private = package.manifest.contains("\npublish = false\n");
        assert_eq!(is_private, package.is_private(), "{}", package.short_name);
    }
    for (name, _) in PRIVATE {
        assert!(packages.iter().any(|package| package.short_name == name));
    }
}

#[test]
fn each_part_is_a_feature_of_the_front_package() {
    let front = include_str!("../../Cargo.toml");
    let missing: Vec<String> = packages()
        .into_iter()
        .map(|package| package.short_name)
        .filter(|name| !INNER.contains(&name.as_str()))
        .filter(|name| !front.contains(&format!("\n{name} = [")))
        .collect();
    assert!(missing.is_empty(), "no feature for {missing:?}");
}

#[test]
fn each_package_has_what_crates_io_shows() {
    let packages = packages();
    assert!(packages.len() > INNER.len());
    for package in packages {
        let name = &package.short_name;
        for file in ["LICENSE", "NOTICE", "README.md", "licenses"] {
            assert!(package.folder.join(file).exists(), "{name} has no {file}");
        }
        for line in [
            "description = ",
            "documentation = \"https://docs.rs/agent-framework-rust",
            "keywords = [",
            "categories = [",
            "readme = ",
            "repository.workspace = true\n",
            "rust-version.workspace = true\n",
            "license.workspace = true\n",
            "include",
        ] {
            let line = format!("\n{line}");
            assert!(package.manifest.contains(&line), "{name} has no{line}");
        }
    }
}

/// A crate only for a test may need this one, too. With a version, crates.io would want both before the other one. Without a version,
/// Cargo leaves it out of the package.
#[test]
fn a_crate_only_for_a_test_has_no_version() {
    for package in packages() {
        let (_, tests) = package
            .manifest
            .split_once("\n[dev-dependencies]\n")
            .unwrap_or_default();
        let tests = tests.split("\n[").next().unwrap_or_default();
        let ours = tests
            .lines()
            .filter(|line| line.starts_with("agent-framework-rust"));
        for line in ours {
            let is_path = line.contains(" = { path = ") && !line.contains("version = ");
            assert!(is_path, "{}: {line}", package.short_name);
        }
    }
}

/// The features of a part that the front package does not have, and why.
const NOT_IN_FRONT: [(&str, &str); 8] = [
    ("cli", "It is a program, and `cargo install` brings it."),
    ("conformance", "The author of a store uses the part itself."),
    ("http", "The author of a store uses the part itself."),
    (
        "schema",
        "It is always on, or the feature of the part has it.",
    ),
    ("testing", "The author of a store uses the part itself."),
    ("testkit", "Only the tests of this repository use it."),
    (
        "wasm",
        "Its build needs more than usual, so nobody could turn on all features.",
    ),
    ("websocket", "The feature `openai-realtime` brings it."),
];

#[test]
fn each_feature_of_a_part_has_a_way_in_the_front_package() {
    let front = include_str!("../../Cargo.toml");
    let mut missing = Vec::new();
    for package in packages() {
        let (_, features) = package
            .manifest
            .split_once("\n[features]\n")
            .unwrap_or_default();
        let features = features.split("\n[").next().unwrap_or_default();
        for name in features.lines().filter_map(|line| line.split_once(" = [")) {
            let name = name.0;
            let is_known =
                name == "default" || NOT_IN_FRONT.iter().any(|(known, _)| *known == name);
            let part = package.short_name.as_str();
            let is_front = part == "agent-framework-rust";
            let has_way = front.contains(&format!("agent-framework-rust-{part}?/{name}\""))
                || front.contains(&format!("agent-framework-rust-{part}/{name}\""));
            if !is_known && !is_front && !has_way && !INNER.contains(&part) {
                missing.push(format!("{part}/{name}"));
            }
        }
    }
    assert!(missing.is_empty(), "no way to {missing:?}");
}
