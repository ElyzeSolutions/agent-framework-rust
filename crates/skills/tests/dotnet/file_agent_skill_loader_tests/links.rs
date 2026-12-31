//! Links, and folders that nobody can list.

use agent_framework_skills::{FileSkillsSource, Skill};
use agent_framework_testkit::symlink;

use crate::disk::{Disk, load, one, resources};

/// A disk with the folder `root`, which has this skill, and a folder `outside` with files that nobody may see.
fn disk(skill: &str) -> Disk {
    let disk = Disk::new();
    disk.write("outside/secret.md", "secret content");
    disk.write("outside/data.json", "{}");
    disk.write("outside/malicious.py", "raise SystemExit");
    disk.write("outside/resources/data.md", "data");
    let text = format!("---\nname: {skill}\ndescription: Links\n---\nBody.");
    disk.write(&format!("root/{skill}/SKILL.md"), &text);
    disk
}

fn source(disk: &Disk) -> FileSkillsSource {
    FileSkillsSource::new([disk.at("root")])
}

/// Makes a folder of the skill that is a link out of it.
fn link(disk: &Disk, at: &str) {
    symlink(disk.at("outside"), disk.at(&format!("root/{at}"))).unwrap();
}

#[tokio::test]
async fn get_skills_async_symlink_in_path_skips_symlinked_resources_async() {
    let disk = disk("symlink-escape-skill");
    disk.write("root/symlink-escape-skill/assets/legit.md", "legit content");
    link(&disk, "symlink-escape-skill/references");
    let skill = one(load(&source(&disk)).await);
    assert_eq!(resources(&skill), ["assets/legit.md"]);
}

#[cfg(unix)]
#[tokio::test]
async fn get_skills_async_symlinked_resource_directory_skips_without_enumerating_async() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let disk = disk("symlink-directory-skip");
    disk.write(
        "root/symlink-directory-skip/assets/legit.md",
        "legit content",
    );
    link(&disk, "symlink-directory-skip/references");
    // With this right nobody can list the folder, so a try would be a warning about it.
    let outside = disk.at("outside");
    fs::set_permissions(&outside, Permissions::from_mode(0o000)).unwrap();
    let source = source(&disk);
    let runtime = tokio::task::spawn_blocking(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        crate::logs::logs_of(|| runtime.block_on(load(&source)))
    });
    let (skills, logs) = runtime.await.unwrap();
    fs::set_permissions(&outside, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(resources(&one(skills)), ["assets/legit.md"]);
    let is_failure = |line: &String| line.contains("Failed to list");
    assert!(!logs.iter().any(is_failure), "{logs:?}");
}

#[tokio::test]
async fn get_skills_async_symlinked_script_directory_skips_without_enumerating_async() {
    let disk = disk("symlink-script-skip");
    link(&disk, "symlink-script-skip/scripts");
    let skill = one(load(&source(&disk)).await);
    assert!(skill.members().scripts().is_empty());
    let script = skill.script("scripts/malicious.py").await;
    assert!(script.unwrap().is_none());
}

#[tokio::test]
async fn get_skills_async_symlinked_intermediate_segment_skips_symlinked_directory_async() {
    let disk = disk("symlink-intermediate");
    link(&disk, "symlink-intermediate/sub");
    let source = source(&disk).with_search_depth(4).unwrap();
    let skill = one(load(&source).await);
    assert_eq!(resources(&skill), [""; 0]);
}

#[cfg(unix)]
#[tokio::test]
async fn get_skills_async_unreadable_subdirectory_still_discovers_sibling_skills_async() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let disk = disk("good-skill");
    let blocked = disk.at("root/blocked");
    fs::create_dir(&blocked).unwrap();
    fs::set_permissions(&blocked, Permissions::from_mode(0o000)).unwrap();
    let skills = load(&source(&disk)).await;
    fs::set_permissions(&blocked, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(crate::disk::names(&skills), ["good-skill"]);
}
