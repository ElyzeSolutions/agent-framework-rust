//! `FileAgentSkillLoaderTests`: which folders and files make a skill.

#[cfg(unix)]
mod unix;

use agent_framework_skills::Skill;

use crate::disk::{Disk, load, names, one, resources, shown};

#[tokio::test]
async fn get_skills_async_search_depth_one_only_root_files_discovered_async() {
    let disk = Disk::new();
    disk.skill("depth-one-skill");
    disk.write("depth-one-skill/top.py", "print('top')");
    disk.write("depth-one-skill/scripts/run.py", "print('hello')");
    let skill = one(load(&disk.source().with_search_depth(1).unwrap()).await);
    assert!(skill.script("scripts/run.py").await.unwrap().is_none());
    assert!(skill.script("top.py").await.unwrap().is_some());
}

#[test]
fn get_skills_async_missing_frontmatter_excludes_skill_async() {
    let disk = Disk::new();
    let file = disk.write("bad-skill/SKILL.md", "No frontmatter here.");
    let error = disk.refused();
    assert!(error.contains(&shown(&file)), "{error}");
}

#[test]
fn get_skills_async_name_mismatches_directory_logs_error_and_excludes_skill_async() {
    let disk = Disk::new();
    let text = "---\nname: actual-skill-name\ndescription: A skill\n---\nBody.";
    let file = disk.write("wrong-dir-name/SKILL.md", text);
    let error = disk.refused();
    let expected = "has frontmatter name 'actual-skill-name' that does not match the directory name 'wrong-dir-name'";
    assert!(error.contains(expected), "{error}");
    assert!(error.contains(&shown(&file)), "{error}");
}

#[test]
fn get_skills_async_files_with_non_matching_extensions_log_and_not_discovered_async() {
    for (file, ending) in [("image.png", ".png"), ("README", "(none)")] {
        let disk = Disk::new();
        disk.skill("ext-skill");
        let skipped = disk.write(&format!("ext-skill/references/{file}"), "not a resource");
        disk.write("ext-skill/references/data.json", "{}");
        let (skills, logs) = disk.load_with_logs();
        assert_eq!(resources(&one(skills)), ["references/data.json"]);
        let expected = format!(
            "DEBUG Skipping file '{}' in skill 'ext-skill': extension '{ending}'",
            shown(&skipped)
        );
        let lines = logs.iter().filter(|line| line.starts_with(&expected));
        assert_eq!(lines.count(), 1, "{logs:?}");
    }
}

#[tokio::test]
async fn get_skills_async_names_differ_only_by_case_skips_skill_async() {
    for (first, second) in [
        ("test.md", "TEST.md"),
        ("refs/test.md", "REFS/test.md"),
        ("scripts/run.py", "scripts/RUN.py"),
        ("\u{e9}.md", "\u{c9}.md"),
        ("scripts/\u{e9}.py", "scripts/\u{c9}.py"),
    ] {
        let disk = Disk::new();
        disk.skill("case-skill");
        disk.skill("other-skill");
        let first = disk.write(&format!("case-skill/{first}"), "first");
        disk.write(&format!("case-skill/{second}"), "second");
        if std::fs::read_to_string(first).unwrap() != "first" {
            // This disk cannot hold both names.
            return;
        }
        assert_eq!(names(&disk.load().await), ["other-skill"], "{second}");
    }
}
