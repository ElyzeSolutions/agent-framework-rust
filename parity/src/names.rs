//! The rule that gives each test of Microsoft its Rust name. README.md explains it.

use std::collections::BTreeSet;

/// The Rust test that belongs to a Python test, with its test target: `core::test_types::test_x::test_y`.
pub fn python(package: &str, id: &str) -> String {
    let mut parts = id.split("::");
    let path = parts.next().unwrap_or_default();
    let file = path.rsplit('/').next().unwrap_or(path);
    let file = file.strip_suffix(".py").unwrap_or(file);
    let names = parts.map(snake_case);
    [target(package), snake_case(file)]
        .into_iter()
        .chain(names)
        .collect::<Vec<_>>()
        .join("::")
}

/// The Rust test that belongs to a .NET test: `dotnet::chat_message_tests::constructor_works`.
pub fn dotnet(id: &str) -> String {
    let names = id.split("::").skip(1).map(snake_case);
    [DOTNET.to_owned()]
        .into_iter()
        .chain(names)
        .collect::<Vec<_>>()
        .join("::")
}

/// The name without topic modules: a large file of Microsoft is split into files such as `test_types/media.rs`, so a test can be
/// `core::test_types::media::test_x`. The class stays when a module has its name.
pub fn without_topics(name: &str, known: &BTreeSet<&str>) -> Option<String> {
    let parts: Vec<&str> = name.split("::").collect();
    let [target, file, modules @ .., test] = parts.as_slice() else {
        return None;
    };
    let classes = modules.iter().map(Some).chain([None]);
    let names = classes.map(|class| match class {
        Some(class) => format!("{target}::{file}::{class}::{test}"),
        None => format!("{target}::{file}::{test}"),
    });
    names.into_iter().find(|name| known.contains(name.as_str()))
}

/// The test target for the tests of .NET.
pub const DOTNET: &str = "dotnet";

/// The test target for a Python package.
pub fn target(package: &str) -> String {
    package.replace('-', "_")
}

/// Splits before a capital letter that follows a small letter, and before the last capital letter of a group when a small
/// letter follows it: `TestMCPSkillA2ATask` becomes `test_mcp_skill_a2a_task`.
fn snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut snake = String::new();
    for (index, letter) in chars.iter().enumerate() {
        let before = index.checked_sub(1).and_then(|index| chars.get(index));
        let after = chars.get(index + 1);
        let new_word = letter.is_uppercase()
            && before.is_some_and(|before| {
                before.is_lowercase() || after.is_some_and(|after| after.is_lowercase())
            });
        // The compiler accepts only one underscore between two words.
        if (new_word || *letter == '_') && !snake.is_empty() && !snake.ends_with('_') {
            snake.push('_');
        }
        if *letter != '_' {
            snake.extend(letter.to_lowercase());
        }
    }
    snake
}
