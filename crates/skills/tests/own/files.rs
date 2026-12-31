//! Rules of skills in folders.

use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_skills::{
    FileSkillsSource, Skill, SkillFrontmatter, SkillsSource, SkillsSourceContext,
};
use tempfile::TempDir;

use crate::logs::logs_of;

/// A folder with the skills `a` and `b`, and a document and a script in `a`.
fn disk() -> TempDir {
    let disk = tempfile::tempdir().unwrap();
    for name in ["a", "b"] {
        let folder = disk.path().join(name);
        fs::create_dir(&folder).unwrap();
        let head = format!("---\nname: {name}\ndescription: A skill.\n---\nBody");
        fs::write(folder.join("SKILL.md"), head).unwrap();
    }
    fs::write(disk.path().join("a/guide.md"), "text").unwrap();
    fs::write(disk.path().join("a/run.py"), "code").unwrap();
    disk
}

async fn load(source: &FileSkillsSource) -> Result<Vec<Arc<dyn Skill>>> {
    source.skills(&SkillsSourceContext::default()).await
}

/// The number of documents and of scripts of the skill `a`.
async fn members(source: &FileSkillsSource) -> (usize, usize) {
    let skills = load(source).await.unwrap();
    let members = skills[0].as_file_skill().unwrap().members();
    (members.resources().len(), members.scripts().len())
}

fn source(disk: &TempDir) -> FileSkillsSource {
    FileSkillsSource::new([disk.path()])
}

#[tokio::test]
async fn an_empty_list_of_endings_means_no_file() {
    let disk = disk();
    let none = [""; 0];
    assert_eq!(members(&source(&disk)).await, (1, 1));
    let documents = source(&disk).with_resource_extensions(none);
    assert_eq!(members(&documents).await, (0, 1));
    let scripts = source(&disk).with_script_extensions(none);
    assert_eq!(members(&scripts).await, (1, 0));
}

#[tokio::test]
async fn an_ending_can_have_large_letters_and_no_point() {
    let disk = disk();
    let source = source(&disk).with_resource_extensions(["MD", ".Py"]);
    assert_eq!(members(&source).await, (2, 1));
}

#[tokio::test]
async fn a_skill_that_is_no_text_does_not_cost_the_others() {
    let disk = disk();
    fs::write(disk.path().join("a/SKILL.md"), b"---\nname: a\xFF\n---\n").unwrap();
    let skills = load(&source(&disk)).await.unwrap();
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].frontmatter().name(), "b");
}

#[tokio::test]
async fn the_model_sees_one_kind_of_line_end() {
    let disk = disk();
    let text = "---\r\nname: a\r\ndescription: A skill.\r\n---\r\nOne\r\nTwo";
    fs::write(disk.path().join("a/SKILL.md"), text).unwrap();
    let skills = load(&source(&disk)).await.unwrap();
    let content = skills[0].content().await.unwrap();
    assert!(content.starts_with("---\nname: a\ndescription: A skill.\n---\nOne\nTwo\n\n"));
}

#[tokio::test]
async fn a_filter_that_panics_is_an_error_of_the_source() {
    let disk = disk();
    let source = source(&disk).with_resource_filter(|_, _| panic!("a mistake of the program"));
    let Err(error) = load(&source).await else {
        panic!("the source has no error");
    };
    assert!(error.message().contains("did not end"), "{error}");
}

#[tokio::test]
async fn a_path_without_a_root_becomes_an_absolute_path() {
    // Cargo runs a test in the folder of its crate.
    let folder = tempfile::tempdir_in(".").unwrap();
    let skill = folder.path().join("a");
    fs::create_dir(&skill).unwrap();
    let head = "---\nname: a\ndescription: A skill.\n---\n";
    fs::write(skill.join("SKILL.md"), head).unwrap();
    let relative = Path::new(".").join(folder.path().file_name().unwrap());
    let skills = load(&FileSkillsSource::new([relative])).await.unwrap();
    assert!(skills[0].as_file_skill().unwrap().path().is_absolute());
}

fn read(yaml: &str) -> Result<SkillFrontmatter> {
    SkillFrontmatter::from_document(&format!("---\n{yaml}\n---\n"), "SKILL.md")
}

/// A half character in one text makes the parser refuse all. The second way to read must not change the other texts.
#[test]
fn six_letters_outside_of_double_quotes_are_no_half_character() {
    let yaml = r#"
name: a
description: \uD800 and \U0000DFFF é
license: 'C:\uDC00'
compatibility: "\\uD800"
allowed-tools: |-
  \uD83D\uDE00
other: "\uD800"
metadata: {"\udfff": x, plain: \uD800}"#;
    let frontmatter = read(yaml).unwrap();
    assert_eq!(frontmatter.description(), r"\uD800 and \U0000DFFF é");
    assert_eq!(frontmatter.license.as_deref(), Some(r"C:\uDC00"));
    assert_eq!(frontmatter.compatibility(), Some(r"\uD800"));
    assert_eq!(frontmatter.allowed_tools.as_deref(), Some(r"\uD83D\uDE00"));
    let metadata = frontmatter.metadata.unwrap();
    assert_eq!(metadata.len(), 1);
    assert_eq!(metadata["plain"], r"\uD800");
}

#[test]
fn our_mark_in_the_yaml_is_not_mixed_up() {
    let yaml = "name: a\ndescription: \u{FDD0} FDD0";
    assert_eq!(read(yaml).unwrap().description(), "\u{FDD0} FDD0");
    let error = read(&format!("{yaml}\nother: \"\\uD800\"")).unwrap_err();
    assert!(
        error.message().contains("invalid YAML frontmatter"),
        "{error}"
    );
}

#[test]
fn a_tab_is_refused_only_before_a_value() {
    read("name: a\ndescription: é one\ttwo\nlicense: \"\\tx\ty\"").unwrap();
    for yaml in [
        "name: a\ndescription: é\nlicense: \t'x'",
        "name: a\ndescription: é\nother: [é,\tb]",
    ] {
        let error = read(yaml).unwrap_err();
        assert!(error.message().contains("line 3: a tab"), "{yaml}: {error}");
    }
}

#[test]
fn more_than_one_document_is_refused() {
    let error = read("name: a\ndescription: A.\n...\nname: b").unwrap_err();
    assert!(
        error.message().contains("invalid YAML frontmatter"),
        "{error}"
    );
}

/// Ten levels with ten aliases each would be ten thousand million texts.
#[test]
fn many_aliases_cost_nothing() {
    let mut yaml = "name: a\ndescription: A.\nl0: &l0 x\n".to_owned();
    for level in 1..=10 {
        let below = format!("*l{}, ", level - 1).repeat(10);
        writeln!(yaml, "l{level}: &l{level} [{below}]").unwrap();
    }
    assert_eq!(read(yaml.trim_end()).unwrap().name(), "a");
}

/// A file that a filter of the program removes has no wrong ending, so the log does not say so.
#[test]
fn a_file_that_a_filter_removes_is_not_in_the_log() {
    let disk = disk();
    let source = source(&disk).with_resource_filter(|_, _| false);
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    let (counts, logs) = logs_of(|| runtime.unwrap().block_on(members(&source)));
    assert_eq!(counts, (0, 1));
    assert!(!logs.iter().any(|line| line.contains("Skipping file")));
}
