//! Finds an agent around another agent that hides something of the inner one.
//!
//! `Agent` has functions with a default, for example `keeps_state`. A type that wraps an agent and forgets one gives the default in the place
//! of the true answer, and the compiler says nothing. So a wrapper must write each function of the trait. The list comes from the trait
//! itself: a new function counts at once.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use syn::visit::{self, Visit};
use syn::{ExprMethodCall, ImplItem, Item, ItemImpl, ItemStruct, Path as Name, TraitItem, Type};

use crate::error::Error;
use crate::files;

const TRAIT: &str = "Agent";
const TRAIT_FILE: &str = "crates/core/src/agent/mod.rs";

/// The wrappers in the crates that do not pass everything on.
pub fn problems(root: &Path) -> Result<Vec<String>, Error> {
    let path = root.join(TRAIT_FILE);
    let mut problems = Vec::new();
    if !path.is_file() {
        return Ok(problems);
    }
    let expected = functions_of_trait(&parse(&path)?);
    if expected.is_empty() {
        problems.push(format!("{TRAIT_FILE}: the trait `{TRAIT}` is not here"));
    }
    let crates = root.join("crates");
    let mut folders = Vec::new();
    for entry in fs::read_dir(&crates).map_err(Error::file(&crates))? {
        let entry = entry.map_err(Error::file(&crates))?;
        folders.push(entry.file_name().to_string_lossy().into_owned());
    }
    folders.sort();
    for folder in folders {
        for file in files::below(&crates.join(&folder).join("src"), "rs")? {
            let name = format!("crates/{folder}/src/{file}");
            let source = parse(&root.join(&name))?;
            let mut found = Found::default();
            found.read(&source.items);
            for agent in &found.agents {
                if !found.is_wrapper(agent) {
                    continue;
                }
                let own = functions_of(agent);
                let missing: Vec<_> = expected.difference(&own).collect();
                for function in missing {
                    problems.push(format!(
                        "{name}: `{}` wraps an agent and does not pass on `{function}`",
                        name_of(&agent.self_ty)
                    ));
                }
            }
        }
    }
    Ok(problems)
}

fn parse(path: &Path) -> Result<syn::File, Error> {
    syn::parse_file(&files::read(path)?).map_err(|source| Error::Rust {
        path: path.to_owned(),
        source,
    })
}

fn functions_of_trait(file: &syn::File) -> BTreeSet<String> {
    let traits = file.items.iter().filter_map(|item| match item {
        Item::Trait(found) if found.ident == TRAIT => Some(found),
        _ => None,
    });
    let items = traits.flat_map(|found| &found.items);
    let functions = items.filter_map(|item| match item {
        TraitItem::Fn(function) => Some(function.sig.ident.to_string()),
        _ => None,
    });
    functions.collect()
}

fn functions_of(agent: &ItemImpl) -> BTreeSet<String> {
    let functions = agent.items.iter().filter_map(|item| match item {
        ImplItem::Fn(function) => Some(function.sig.ident.to_string()),
        _ => None,
    });
    functions.collect()
}

fn name_of(kind: &Type) -> String {
    let segment = match kind {
        Type::Path(path) => path.path.segments.last(),
        _ => None,
    };
    segment.map_or_else(|| "?".to_owned(), |segment| segment.ident.to_string())
}

/// The agents and the types of one file.
#[derive(Default)]
struct Found<'a> {
    agents: Vec<&'a ItemImpl>,
    types: Vec<&'a ItemStruct>,
}

impl<'a> Found<'a> {
    fn read(&mut self, items: &'a [Item]) {
        for item in items {
            match item {
                Item::Impl(found) if is_agent(found) => self.agents.push(found),
                Item::Struct(kind) => self.types.push(kind),
                Item::Mod(module) => {
                    if let Some((_, items)) = &module.content {
                        self.read(items);
                    }
                }
                _ => {}
            }
        }
    }
}

impl Found<'_> {
    /// An agent wraps another one when it holds one, or when one of its functions calls the same function of something else.
    fn is_wrapper(&self, agent: &ItemImpl) -> bool {
        let mut names = Names::default();
        names.visit_generics(&agent.generics);
        names.0.contains(TRAIT)
            || self.holders().contains(&name_of(&agent.self_ty))
            || agent.items.iter().any(passes_on)
    }

    /// The types of this file that hold an agent, also through another type of the file.
    fn holders(&self) -> BTreeSet<String> {
        let mut holders = BTreeSet::from([TRAIT.to_owned()]);
        loop {
            let count = holders.len();
            for kind in &self.types {
                let mut names = Names::default();
                names.visit_generics(&kind.generics);
                names.visit_fields(&kind.fields);
                if !names.0.is_disjoint(&holders) {
                    holders.insert(kind.ident.to_string());
                }
            }
            if holders.len() == count {
                return holders;
            }
        }
    }
}

fn is_agent(found: &ItemImpl) -> bool {
    let last = found
        .trait_
        .as_ref()
        .and_then(|(path, _)| path.segments.last());
    last.is_some_and(|last| last.ident == TRAIT)
}

fn passes_on(item: &ImplItem) -> bool {
    let ImplItem::Fn(function) = item else {
        return false;
    };
    let name = function.sig.ident.to_string();
    // Each agent asks its tools and its providers for these, and tells its providers what a host did. This alone makes no wrapper.
    if ["history_keys", "note", "state_ids"].contains(&name.as_str()) {
        return false;
    }
    let mut calls = Calls::default();
    calls.visit_block(&function.block);
    calls.0.contains(&name)
}

/// The last word of each path.
#[derive(Default)]
struct Names(BTreeSet<String>);

impl<'a> Visit<'a> for Names {
    fn visit_path(&mut self, path: &'a Name) {
        let last = path.segments.last();
        self.0.extend(last.map(|last| last.ident.to_string()));
        visit::visit_path(self, path);
    }
}

/// The names of the functions that are called on something.
#[derive(Default)]
struct Calls(BTreeSet<String>);

impl<'a> Visit<'a> for Calls {
    fn visit_expr_method_call(&mut self, call: &'a ExprMethodCall) {
        self.0.insert(call.method.to_string());
        visit::visit_expr_method_call(self, call);
    }
}
