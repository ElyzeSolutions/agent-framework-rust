//! Reads the tests in the sources of Microsoft. It does not run any of their code.

mod csharp;
mod csharp_tokens;
mod cursor;
mod python;

use std::path::Path;

use crate::error::Error;
use crate::files;
use crate::sources::Language;

/// Lists the tests of one package: `tests/core/test_types.py::TestX::test_y`.
pub fn tests(language: Language, package: &Path) -> Result<Vec<String>, Error> {
    if !package.is_dir() {
        let message = format!("{}: this package does not exist", package.display());
        return Err(Error::Upstream(message));
    }
    let extension = match language {
        Language::Python => "py",
        Language::Dotnet => "cs",
    };
    let mut found = Vec::new();
    for file in files::below(package, extension)? {
        if language == Language::Python && !is_pytest_file(&file) {
            continue;
        }
        let source = files::read(&package.join(&file))?;
        let names = match language {
            Language::Python => python::tests(&source),
            Language::Dotnet => csharp::tests(&source),
        };
        found.extend(names.iter().map(|name| format!("{file}::{name}")));
    }
    Ok(found)
}

/// The file names that pytest collects.
fn is_pytest_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    file.starts_with("tests/") && (name.starts_with("test_") || name.ends_with("_test.py"))
}
