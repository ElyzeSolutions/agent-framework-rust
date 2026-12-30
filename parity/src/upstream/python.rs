//! Finds the tests in a Python source file.
//!
//! It follows the rules of pytest: functions whose names start with `test`, at the top level or in classes whose names start
//! with `Test`. A function inside another function is a helper. It reads one file at a time, so it cannot follow a base class or
//! a name from another file. It returns those as doubts.

use std::collections::BTreeSet;

use super::cursor::Cursor;
use super::python_lines::{Line, lines};
use super::{Doubt, Found};

struct Class {
    /// The class around it.
    parent: Option<usize>,
    name: String,
    /// Without the module and the type arguments.
    bases: Vec<String>,
    has_init: bool,
    tests: Vec<String>,
}

enum Scope {
    Class(usize),
    Function,
}

/// The names of a file that matter for pytest. `None` stands for the top level.
#[derive(Default)]
struct File {
    classes: Vec<Class>,
    tests: Vec<(Option<usize>, String)>,
    /// Names such as `test_alias = test_x` that do not come from `def` or `class`.
    bound: Vec<(Option<usize>, String)>,
}

/// Returns the names of the tests in their order: `TestX::test_y`. Inherited tests are at the end.
pub fn tests(source: &str) -> Found {
    let file = File::read(source);
    let own = file.tests.iter();
    let own = own.filter(|(class, _)| class.is_none_or(|class| file.collects(class)));
    let mut names: Vec<String> = own.map(|(class, name)| file.path(*class, name)).collect();
    let mut doubts = Vec::new();
    for (index, class) in file.classes.iter().enumerate() {
        if !class.parent.is_none_or(|parent| file.collects(parent)) {
            continue;
        }
        let inherited = file.inherited(index);
        if file.collects(index) {
            names.extend(inherited.iter().map(|name| file.path(Some(index), name)));
        }
        let looks_like_test =
            class.name.starts_with("Test") || !class.tests.is_empty() || !inherited.is_empty();
        if let (true, Some(base)) = (looks_like_test, file.unknown_base(index)) {
            doubts.push(Doubt {
                name: file.path(class.parent, &class.name),
                reason: format!("its base class `{base}` is not in this file"),
            });
        }
    }
    for (class, name) in &file.bound {
        if class.is_none_or(|class| file.collects(class)) {
            doubts.push(Doubt {
                name: file.path(*class, name),
                reason: "the name comes from an assignment or an import".to_owned(),
            });
        }
    }
    // A second function with the same name replaces the first one.
    let mut seen = BTreeSet::new();
    names.retain(|name| seen.insert(name.clone()));
    Found {
        tests: names,
        doubts,
    }
}

impl File {
    fn read(source: &str) -> Self {
        let mut file = Self::default();
        let mut blocks: Vec<(usize, Scope)> = Vec::new();
        let mut is_fixture = false;
        for Line { indent, code } in lines(source) {
            while blocks.last().is_some_and(|(block, _)| *block >= indent) {
                blocks.pop();
            }
            let class = match blocks.last() {
                Some((_, Scope::Function)) => continue,
                Some((_, Scope::Class(class))) => Some(*class),
                None => None,
            };
            if let Some(decorator) = code.strip_prefix('@') {
                is_fixture |= last_part(decorator) == "fixture";
                continue;
            }
            let code = code.strip_prefix("async ").unwrap_or(&code).trim_start();
            if let Some(name) = declared(code, "def ") {
                file.function(class, name, is_fixture);
                blocks.push((indent, Scope::Function));
            } else if let Some(name) = declared(code, "class ") {
                blocks.push((indent, Scope::Class(file.classes.len())));
                file.classes.push(Class {
                    parent: class,
                    name,
                    bases: bases(code),
                    has_init: false,
                    tests: Vec::new(),
                });
            } else {
                let names = assigned(code).into_iter().chain(imported(code));
                let names = names.filter(|name| {
                    name.starts_with("test") || name.starts_with("Test") || name == "__test__"
                });
                file.bound.extend(names.map(|name| (class, name)));
            }
            is_fixture = false;
        }
        file
    }

    fn function(&mut self, class: Option<usize>, name: String, is_fixture: bool) {
        let class_of = class.and_then(|class| self.classes.get_mut(class));
        if name.starts_with("test") && !is_fixture {
            if let Some(class) = class_of {
                class.tests.push(name.clone());
            }
            self.tests.push((class, name));
        } else if let (Some(class), "__init__" | "__new__") = (class_of, name.as_str()) {
            class.has_init = true;
        }
    }

    fn path(&self, class: Option<usize>, name: &str) -> String {
        match class.and_then(|class| self.classes.get(class)) {
            Some(class) => format!("{}::{name}", self.path(class.parent, &class.name)),
            None => name.to_owned(),
        }
    }

    /// pytest leaves out a class with a constructor, but not when it comes from `unittest`.
    fn collects(&self, class: usize) -> bool {
        self.classes.get(class).is_some_and(|found| {
            let is_test = self.is_unittest(class)
                || found.name.starts_with("Test") && !self.any(class, &|class| class.has_init);
            is_test && found.parent.is_none_or(|parent| self.collects(parent))
        })
    }

    fn is_unittest(&self, class: usize) -> bool {
        self.any(class, &|class| {
            class.bases.iter().any(|base| is_unittest_base(base))
        })
    }

    /// Asks a class and all its base classes in this file.
    fn any(&self, class: usize, question: &dyn Fn(&Class) -> bool) -> bool {
        let mut line = self.line(class).into_iter();
        line.any(|class| self.classes.get(class).is_some_and(question))
    }

    /// The class itself and then its base classes in this file.
    fn line(&self, class: usize) -> Vec<usize> {
        let bases = self.classes.get(class).into_iter();
        let bases = bases.flat_map(|found| &found.bases);
        let known = bases.filter_map(|base| self.base(class, base));
        let above = known.flat_map(|base| self.line(base));
        [class].into_iter().chain(above).collect()
    }

    /// A base class stands before its class, so this never goes in a circle.
    fn base(&self, class: usize, base: &str) -> Option<usize> {
        let before = self.classes.get(..class)?;
        before.iter().rposition(|found| found.name == base)
    }

    fn inherited(&self, class: usize) -> Vec<String> {
        let own = self.classes.get(class).map(|class| &class.tests);
        let line = self.line(class).into_iter().skip(1);
        let above = line.filter_map(|base| self.classes.get(base));
        let names = above.flat_map(|base| &base.tests);
        let new = names.filter(|name| !own.is_some_and(|own| own.contains(name)));
        new.cloned().collect()
    }

    fn unknown_base(&self, class: usize) -> Option<&str> {
        self.line(class).into_iter().find_map(|class| {
            let mut bases = self.classes.get(class)?.bases.iter();
            let unknown = bases.find(|base| {
                let is_plain = matches!(base.as_str(), "object" | "ABC" | "Generic" | "Protocol");
                !is_plain && !is_unittest_base(base) && self.base(class, base).is_none()
            });
            unknown.map(String::as_str)
        })
    }
}

fn is_unittest_base(base: &str) -> bool {
    matches!(base, "TestCase" | "IsolatedAsyncioTestCase")
}

fn declared(code: &str, keyword: &str) -> Option<String> {
    let rest = code.strip_prefix(keyword)?;
    Some(Cursor::new(rest.trim_start()).word())
}

/// `pytest.fixture(name="x")` is `fixture`.
fn last_part(name: &str) -> &str {
    let end = name.find(['(', '[']).unwrap_or(name.len());
    let name = name.get(..end).unwrap_or(name).trim();
    name.rsplit('.').next().unwrap_or(name)
}

/// Reads `class A(B, c.D[E], metaclass=F):`.
fn bases(code: &str) -> Vec<String> {
    let mut depth = 0_usize;
    let mut inside = String::new();
    for letter in code.chars() {
        depth = match letter {
            '(' | '[' | '{' => depth + 1,
            ')' | ']' | '}' => depth.saturating_sub(1),
            ':' if depth == 0 => break,
            _ => depth,
        };
        // Type arguments can have commas, so they go away here.
        if depth == 1 && !matches!(letter, '(' | ')' | ']' | '}') {
            inside.push(letter);
        }
    }
    let bases = inside.split(',').filter(|part| !part.contains('='));
    let bases = bases.map(|part| last_part(part).to_owned());
    bases.filter(|base| !base.is_empty()).collect()
}

/// The names on the left of `a, b = ...` and `a: T = ...`.
fn assigned(code: &str) -> Vec<String> {
    let names = match code.split_once('=') {
        Some((left, right)) if !right.starts_with('=') => left,
        _ => "",
    };
    let names = names.split(',').filter_map(|name| name.split(':').next());
    let is_name = |name: &&str| Cursor::new(name).word() == **name;
    let names = names.map(str::trim).filter(is_name);
    names.map(str::to_owned).collect()
}

/// The names that `from a import b, c as d` gives.
fn imported(code: &str) -> Vec<String> {
    let names = match code.split_once(" import ") {
        Some((from, names)) if from.starts_with("from ") => names,
        _ => "",
    };
    let names = names.trim_matches([' ', '(', ')']).split(',');
    let names = names.filter_map(|name| name.split_whitespace().last());
    names.map(str::to_owned).collect()
}
