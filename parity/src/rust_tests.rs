//! Finds our Rust tests by reading the sources. It needs no build.
//!
//! It follows the `mod` lines from the root of a test target, as the compiler does. A test that a macro writes is not visible.

mod attributes;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use syn::{Item, ItemFn, ItemMod};

pub use attributes::Runs;
use attributes::{is_ignored_without_reason, is_test, text_of};

use crate::error::Error;
use crate::files;

/// A Rust test. Two crates can have a test with the same target and name.
pub struct RustTest {
    /// The source files, below the root of the repository.
    pub files: Vec<String>,
    /// The best of these files.
    pub runs: Runs,
}

/// The tests of the asked targets by name, `core::test_types::test_x::test_y`, and what is wrong with them.
#[derive(Default)]
pub struct Found {
    pub tests: BTreeMap<String, RustTest>,
    pub problems: Vec<String>,
}

pub fn find(root: &Path, targets: &BTreeSet<String>) -> Result<Found, Error> {
    let mut found = Found::default();
    let crates = root.join("crates");
    if !crates.is_dir() {
        return Ok(found);
    }
    let entries = fs::read_dir(&crates).map_err(Error::file(&crates))?;
    let mut folders = Vec::new();
    for entry in entries {
        folders.push(entry.map_err(Error::file(&crates))?.path().join("tests"));
    }
    folders.sort();
    for tests in folders {
        for target in targets {
            let folder = tests.join(target);
            let mut reader = Reader {
                root,
                found: &mut found,
                seen: BTreeSet::new(),
            };
            for main in [folder.join("main.rs"), tests.join(format!("{target}.rs"))] {
                if main.is_file() {
                    let module = Module {
                        name: target.clone(),
                        children: main.with_file_name(""),
                        runs: Runs::Always,
                    };
                    reader.file(&main, &module)?;
                }
            }
            reader.report_lost_files(&folder)?;
        }
        report_hyphens(root, &tests, targets, &mut found.problems)?;
    }
    Ok(found)
}

/// `tests/azure-cosmos/` is another target than `azure_cosmos`, so its tests would not count.
fn report_hyphens(
    root: &Path,
    tests: &Path,
    targets: &BTreeSet<String>,
    problems: &mut Vec<String>,
) -> Result<(), Error> {
    if !tests.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(tests).map_err(Error::file(tests))? {
        let path = entry.map_err(Error::file(tests))?.path();
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let target = name.replace('-', "_");
        if target != name && targets.contains(&target) {
            let place = place(root, &path);
            problems.push(format!(
                "{place}: use the name `{target}`, with `_` for `-`"
            ));
        }
    }
    Ok(())
}

fn place(root: &Path, path: &Path) -> String {
    let below = path.strip_prefix(root).unwrap_or(path);
    below.display().to_string().replace('\\', "/")
}

struct Module {
    /// With its target: `core::test_types`.
    name: String,
    /// The folder for the files of its modules.
    children: PathBuf,
    /// What its attributes and those of the modules around it say.
    runs: Runs,
}

struct Reader<'a> {
    root: &'a Path,
    found: &'a mut Found,
    seen: BTreeSet<PathBuf>,
}

impl Reader<'_> {
    fn file(&mut self, path: &Path, module: &Module) -> Result<(), Error> {
        let file = syn::parse_file(&files::read(path)?).map_err(|source| Error::Rust {
            path: path.to_owned(),
            source,
        })?;
        self.seen.insert(path.to_owned());
        // `#![cfg(...)]` at the top of the file.
        let runs = module.runs.min(attributes::runs(&file.attrs));
        self.items(&file.items, path, module, runs)
    }

    fn items(
        &mut self,
        items: &[Item],
        path: &Path,
        module: &Module,
        runs: Runs,
    ) -> Result<(), Error> {
        for item in items {
            match item {
                Item::Fn(function) if function.attrs.iter().any(is_test) => {
                    self.test(function, path, module, runs);
                }
                Item::Mod(child) => self.module(child, path, module, runs)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn module(
        &mut self,
        child: &ItemMod,
        path: &Path,
        module: &Module,
        runs: Runs,
    ) -> Result<(), Error> {
        let name = plain(&child.ident.to_string());
        let mut inside = Module {
            name: format!("{}::{name}", module.name),
            children: module.children.join(&name),
            runs: runs.min(attributes::runs(&child.attrs)),
        };
        if let Some((_, items)) = &child.content {
            return self.items(items, path, &inside, inside.runs);
        }
        let named = child.attrs.iter().find_map(|line| text_of(line, "path"));
        let files = if let Some(named) = named {
            let file = path.with_file_name(named);
            inside.children = file.with_file_name("");
            vec![file]
        } else {
            let file = module.children.join(format!("{name}.rs"));
            vec![file, inside.children.join("mod.rs")]
        };
        if let Some(file) = files.iter().find(|file| file.is_file()) {
            return self.file(file, &inside);
        }
        let problem = format!("{}: no file for `mod {name}`", self.place(path));
        self.found.problems.push(problem);
        Ok(())
    }

    fn test(&mut self, function: &ItemFn, path: &Path, module: &Module, runs: Runs) {
        let name = plain(&function.sig.ident.to_string());
        let name = format!("{}::{name}", module.name);
        let place = self.place(path);
        if is_ignored_without_reason(&function.attrs) {
            self.found.problems.push(format!(
                "{place}: `{name}` is ignored without a reason, write #[ignore = \"reason\"]"
            ));
        }
        let runs = runs.min(attributes::runs(&function.attrs));
        let test = self.found.tests.entry(name).or_insert(RustTest {
            files: Vec::new(),
            runs,
        });
        test.files.push(place);
        test.runs = test.runs.max(runs);
    }

    /// A file that no `mod` line names is never compiled, so its tests never run.
    fn report_lost_files(&mut self, folder: &Path) -> Result<(), Error> {
        let why = if self.seen.is_empty() {
            "cargo needs a main.rs in the folder of the test target"
        } else {
            "no `mod` line names this file"
        };
        for file in files::below(folder, "rs")? {
            let path = folder.join(file);
            if !self.seen.contains(&path) {
                let place = self.place(&path);
                let problem = format!("{place}: {why}");
                self.found.problems.push(problem);
            }
        }
        Ok(())
    }

    fn place(&self, path: &Path) -> String {
        place(self.root, path)
    }
}

/// `r#type` is only a way to write `type`.
fn plain(name: &str) -> String {
    name.strip_prefix("r#").unwrap_or(name).to_owned()
}
