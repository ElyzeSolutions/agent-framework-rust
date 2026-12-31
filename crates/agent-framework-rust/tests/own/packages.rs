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

struct Package {
    folder: PathBuf,
    /// The name of the folder, written as in the name of a package.
    short_name: String,
    manifest: String,
}

/// All packages in `crates` that go to crates.io.
fn packages() -> Vec<Package> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let folders = fs::read_dir(crates).unwrap().map(|entry| entry.unwrap());
    let packages = folders.filter_map(|entry| {
        let manifest = fs::read_to_string(entry.path().join("Cargo.toml")).ok()?;
        let short_name = entry.file_name().to_str()?.replace('_', "-");
        Some(Package {
            folder: entry.path(),
            short_name,
            manifest,
        })
    });
    packages
        .filter(|package| !package.manifest.contains("\npublish = false\n"))
        .collect()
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
            "include.workspace = true\n",
        ] {
            let line = format!("\n{line}");
            assert!(package.manifest.contains(&line), "{name} has no{line}");
        }
    }
}
