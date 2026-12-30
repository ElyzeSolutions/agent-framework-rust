//! Finds our Rust tests by reading the sources. It needs no build.
//!
//! It follows the `mod` lines from the root of a test target, as the compiler does. A test that a macro writes is not visible.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Item, ItemFn, ItemMod, Lit, Meta, Token};

use crate::error::Error;
use crate::files;

/// A Rust test. Two crates can have a test with the same target and name.
pub struct RustTest {
    /// The source files, below the root of the repository.
    pub files: Vec<String>,
    /// `#[ignore]` is not on the test in one of the files.
    pub runs: bool,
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
            for main in [folder.join("main.rs"), tests.join(format!("{target}.rs"))] {
                if main.is_file() {
                    let mut reader = Reader {
                        root,
                        found: &mut found,
                        seen: BTreeSet::new(),
                    };
                    reader.file(&main, target, &main.with_file_name(""))?;
                    reader.report_lost_files(&folder)?;
                }
            }
        }
    }
    Ok(found)
}

struct Reader<'a> {
    root: &'a Path,
    found: &'a mut Found,
    seen: BTreeSet<PathBuf>,
}

impl Reader<'_> {
    /// Reads a source file. `children` is the folder for the files of its modules.
    fn file(&mut self, path: &Path, module: &str, children: &Path) -> Result<(), Error> {
        let file = syn::parse_file(&files::read(path)?).map_err(|source| Error::Rust {
            path: path.to_owned(),
            source,
        })?;
        self.seen.insert(path.to_owned());
        self.items(&file.items, path, module, children)
    }

    fn items(
        &mut self,
        items: &[Item],
        path: &Path,
        module: &str,
        children: &Path,
    ) -> Result<(), Error> {
        for item in items {
            match item {
                Item::Fn(function) if function.attrs.iter().any(is_test) => {
                    self.test(function, path, module);
                }
                Item::Mod(child) => self.module(child, path, module, children)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn module(
        &mut self,
        child: &ItemMod,
        path: &Path,
        module: &str,
        children: &Path,
    ) -> Result<(), Error> {
        let name = plain(&child.ident.to_string());
        let inside = format!("{module}::{name}");
        if let Some((_, items)) = &child.content {
            return self.items(items, path, &inside, &children.join(&name));
        }
        let named = child.attrs.iter().find_map(|line| text_of(line, "path"));
        let (files, folder) = match named {
            Some(named) => {
                let file = path.with_file_name(named);
                let folder = file.with_file_name("");
                (vec![file], folder)
            }
            None => (
                vec![
                    children.join(format!("{name}.rs")),
                    children.join(&name).join("mod.rs"),
                ],
                children.join(&name),
            ),
        };
        if let Some(file) = files.iter().find(|file| file.is_file()) {
            return self.file(file, &inside, &folder);
        }
        let problem = format!("{}: no file for `mod {name}`", self.place(path));
        self.found.problems.push(problem);
        Ok(())
    }

    fn test(&mut self, function: &ItemFn, path: &Path, module: &str) {
        let name = format!("{module}::{}", plain(&function.sig.ident.to_string()));
        let place = self.place(path);
        let ignored = ignore_rule(&function.attrs);
        if ignored.is_some_and(|rule| !rule.has_reason) {
            self.found.problems.push(format!(
                "{place}: `{name}` is ignored without a reason, write #[ignore = \"reason\"]"
            ));
        }
        let test = self.found.tests.entry(name).or_insert(RustTest {
            files: Vec::new(),
            runs: false,
        });
        test.files.push(place);
        test.runs |= ignored.is_none_or(|rule| rule.has_condition);
    }

    /// A file that no `mod` line names is never compiled, so its tests never run.
    fn report_lost_files(&mut self, folder: &Path) -> Result<(), Error> {
        for file in files::below(folder, "rs")? {
            let path = folder.join(file);
            if !self.seen.contains(&path) {
                let place = self.place(&path);
                let problem = format!("{place}: no `mod` line names this file");
                self.found.problems.push(problem);
            }
        }
        Ok(())
    }

    fn place(&self, path: &Path) -> String {
        let below = path.strip_prefix(self.root).unwrap_or(path);
        below.display().to_string().replace('\\', "/")
    }
}

/// `r#type` is only a way to write `type`.
fn plain(name: &str) -> String {
    name.strip_prefix("r#").unwrap_or(name).to_owned()
}

/// Accepts `#[test]` and the forms of the async runtimes, such as `#[tokio::test]`.
fn is_test(line: &Attribute) -> bool {
    let last = line.path().segments.last();
    last.is_some_and(|last| last.ident == "test")
}

/// Reads the text in `#[name = "text"]`.
fn text_of(line: &Attribute, name: &str) -> Option<String> {
    match &line.meta {
        Meta::NameValue(pair) if pair.path.is_ident(name) => text(&pair.value),
        _ => None,
    }
}

fn text(value: &Expr) -> Option<String> {
    match value {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(text) => Some(text.value()),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Ignore {
    has_reason: bool,
    /// `#[cfg_attr(windows, ignore)]`: the test still runs elsewhere.
    has_condition: bool,
}

fn ignore_rule(lines: &[Attribute]) -> Option<Ignore> {
    lines.iter().find_map(|line| {
        if line.path().is_ident("cfg_attr") {
            let list = Punctuated::<Meta, Token![,]>::parse_terminated;
            let parts = line.parse_args_with(list).ok()?;
            let mut added = parts.iter().skip(1);
            added.find_map(|meta| ignore_meta(meta, true))
        } else {
            ignore_meta(&line.meta, false)
        }
    })
}

fn ignore_meta(meta: &Meta, has_condition: bool) -> Option<Ignore> {
    let reason = match meta {
        Meta::NameValue(pair) => text(&pair.value),
        Meta::Path(_) | Meta::List(_) => None,
    };
    meta.path().is_ident("ignore").then(|| Ignore {
        has_reason: reason.is_some_and(|reason| !reason.trim().is_empty()),
        has_condition,
    })
}
