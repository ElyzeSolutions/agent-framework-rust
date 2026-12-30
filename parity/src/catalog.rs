//! The lists of Microsoft's tests in `catalog/`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::files;
use crate::sources::{self, Language, Source};
use crate::{names, upstream};

/// A test in a catalog.
pub struct Listed {
    /// The line in the catalog: `tests/core/test_types.py::TestX::test_y`.
    pub id: String,
    /// The name of the Rust test that belongs to it.
    pub rust: String,
}

/// The tests of one package.
pub struct Catalog {
    pub language: Language,
    pub package: String,
    pub tests: Vec<Listed>,
}

impl Listed {
    pub fn file(&self) -> &str {
        self.id.split("::").next().unwrap_or_default()
    }
}

/// Reads all catalogs of the sources.
pub fn read(parity: &Path, sources: &[Source]) -> Result<Vec<Catalog>, Error> {
    let mut catalogs = Vec::new();
    for source in sources {
        for package in &source.packages {
            let text = files::read(&parity.join(catalog_file(source, package)))?;
            let listed = |id: &str| Listed {
                id: id.to_owned(),
                rust: match source.language {
                    Language::Python => names::python(package, id),
                    Language::Dotnet => names::dotnet(id),
                },
            };
            catalogs.push(Catalog {
                language: source.language,
                package: package.clone(),
                tests: text.lines().map(listed).collect(),
            });
        }
    }
    Ok(catalogs)
}

/// Writes the catalogs from the clones. Returns the number of tests for each package.
pub fn write(
    root: &Path,
    given: &BTreeMap<String, PathBuf>,
) -> Result<Vec<(String, usize)>, Error> {
    let mut counts = Vec::new();
    for (file, tests) in build(root, given)? {
        let path = root.join("parity").join(&file);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(Error::file(folder))?;
        }
        let text = tests.join("\n") + "\n";
        fs::write(&path, text).map_err(Error::file(&path))?;
        counts.push((file, tests.len()));
    }
    Ok(counts)
}

/// Compares the catalogs with the clones and returns the differences.
pub fn differences(root: &Path, given: &BTreeMap<String, PathBuf>) -> Result<Vec<String>, Error> {
    let parity = root.join("parity");
    let expected = build(root, given)?;
    let mut problems = Vec::new();
    for (file, tests) in &expected {
        let path = parity.join(file);
        let text = if path.exists() {
            files::read(&path)?
        } else {
            String::new()
        };
        if !text.lines().eq(tests.iter().map(String::as_str)) {
            problems.push(format!(
                "parity/{file} is not up to date, run `parity catalog`"
            ));
        }
    }
    let known: BTreeSet<&String> = expected.iter().map(|(file, _)| file).collect();
    for file in files::below(&parity.join("catalog"), "txt")? {
        let file = format!("catalog/{file}");
        if !known.contains(&file) {
            problems.push(format!("parity/{file} belongs to no package"));
        }
    }
    Ok(problems)
}

fn build(
    root: &Path,
    given: &BTreeMap<String, PathBuf>,
) -> Result<Vec<(String, Vec<String>)>, Error> {
    let sources = sources::read(&root.join("parity"))?;
    let clones = sources::clones(root, &sources, given)?;
    let mut catalogs = Vec::new();
    for (source, clone) in sources.iter().zip(clones) {
        for package in &source.packages {
            let folder = clone.join(&source.folder).join(package);
            let tests = upstream::tests(source.language, &folder)?;
            catalogs.push((catalog_file(source, package), tests));
        }
    }
    Ok(catalogs)
}

fn catalog_file(source: &Source, package: &str) -> String {
    let folder = match source.language {
        Language::Python => "python",
        Language::Dotnet => "dotnet",
    };
    format!("catalog/{folder}/{package}.txt")
}
