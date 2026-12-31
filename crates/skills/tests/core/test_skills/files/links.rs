//! Nothing below a root leads out of it.

use std::fs;
use std::path::{Path, PathBuf};

use agent_framework_core::ToolContext;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_skills::{FileSkill, FileSkillScript, SkillResource};
use agent_framework_testkit::symlink;

use super::super::support::{Output, failed, said};
use super::{Disk, absolute, documents, load, one, scripts, skill_names};

const LINK: &str = "has a symbolic link or reparse point in its path";
const OUTSIDE: &str = "references a path outside the skill directory";
const MISSING: &str = "not found in skill directory";

/// Reads a document of a skill.
async fn read(skill: &FileSkill, name: &str) -> Output {
    let resource = skill.members().resource(name).unwrap();
    resource.read(ToolContext::default()).await
}

/// The text of the error when a file is refused.
fn refused(output: Output) -> String {
    let error = failed(output);
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    error.message().to_owned()
}

/// A disk with the skill `my-skill`, which has these files, and a file `secret.md` outside of it.
fn with(files: &[&str]) -> Disk {
    let disk = Disk::new();
    disk.skill("root/my-skill");
    disk.write("outside/secret.md", "secret");
    for file in files {
        disk.write(&format!("root/my-skill/{file}"), "safe");
    }
    disk
}

async fn load_root(disk: &Disk) -> Vec<FileSkill> {
    load(&agent_framework_skills::FileSkillsSource::new([
        disk.at("root")
    ]))
    .await
}

/// The code of a script with this path in the folder of this skill.
async fn source_of(root: &Path, skill: &Path, file: PathBuf) -> Result<String, Error> {
    let script = FileSkillScript::new("file", file)?.within(root, skill)?;
    script.source().await
}

async fn is_refused(root: &Path, skill: &Path, file: PathBuf, expected: &str) {
    let error = source_of(root, skill, file).await.unwrap_err();
    assert!(error.message().contains(expected), "{error}");
}

mod test_read_skill_resource {
    use super::*;

    #[tokio::test]
    async fn test_reads_valid_resource() {
        let disk = with(&[]);
        disk.write("root/my-skill/references/FAQ.md", "FAQ content here");
        let skill = one(load_root(&disk).await);
        assert_eq!(
            said(read(&skill, "references/FAQ.md").await),
            "FAQ content here"
        );
    }

    #[tokio::test]
    async fn test_nonexistent_file_raises() {
        let disk = with(&["guide.md"]);
        let skill = one(load_root(&disk).await);
        fs::remove_file(disk.at("root/my-skill/guide.md")).unwrap();
        let expected = format!(
            "Resource file 'guide.md' not found in skill directory '{}'.",
            disk.at("root/my-skill").display()
        );
        assert_eq!(refused(read(&skill, "guide.md").await), expected);
    }

    #[tokio::test]
    async fn test_reads_resource_with_exact_casing() {
        let disk = with(&["references/FAQ.md"]);
        let skill = one(load_root(&disk).await);
        assert_eq!(said(read(&skill, "REFERENCES/faq.md").await), "safe");
    }

    #[tokio::test]
    async fn test_path_traversal_blocked_at_discovery() {
        let disk = with(&[]);
        disk.write("root/secret.md", "secret");
        assert_eq!(documents(&one(load_root(&disk).await)), [""; 0]);
    }
}

mod test_symlink_detection {
    use super::*;

    #[tokio::test]
    async fn test_detects_symlinked_file() {
        let disk = with(&[]);
        let (root, skill) = (disk.at("root"), disk.at("root/my-skill"));
        symlink(disk.at("outside/secret.md"), skill.join("link.md")).unwrap();
        is_refused(&root, &skill, skill.join("link.md"), LINK).await;
    }

    #[tokio::test]
    async fn test_detects_symlinked_directory() {
        let disk = with(&[]);
        let (root, skill) = (disk.at("root"), disk.at("root/my-skill"));
        symlink(disk.at("outside"), skill.join("linked-dir")).unwrap();
        is_refused(&root, &skill, skill.join("linked-dir/secret.md"), LINK).await;
    }

    #[tokio::test]
    async fn test_returns_false_for_regular_files() {
        let disk = with(&["doc.txt"]);
        let (root, skill) = (disk.at("root"), disk.at("root/my-skill"));
        let source = source_of(&root, &skill, skill.join("doc.txt")).await;
        assert_eq!(source.unwrap(), "safe");
    }

    #[tokio::test]
    async fn test_discover_skips_symlinked_resource() {
        let disk = with(&["references/safe.md"]);
        let link = disk.at("root/my-skill/references/leak.md");
        symlink(disk.at("outside/secret.md"), link).unwrap();
        assert_eq!(
            documents(&one(load_root(&disk).await)),
            ["references/safe.md"]
        );
    }

    #[tokio::test]
    async fn test_read_rejects_resource_replaced_with_symlink() {
        let disk = with(&["references/guide.md"]);
        let skill = one(load_root(&disk).await);
        let guide = disk.at("root/my-skill/references/guide.md");
        fs::remove_file(&guide).unwrap();
        symlink(disk.at("outside/secret.md"), guide).unwrap();
        assert!(refused(read(&skill, "references/guide.md").await).contains(LINK));
    }

    #[tokio::test]
    async fn test_read_rejects_skill_directory_replaced_with_symlink() {
        let disk = with(&["guide.md"]);
        let skill = one(load_root(&disk).await);
        disk.write("decoy/guide.md", "attacker content");
        fs::remove_dir_all(disk.at("root/my-skill")).unwrap();
        symlink(disk.at("decoy"), disk.at("root/my-skill")).unwrap();
        assert!(refused(read(&skill, "guide.md").await).contains(LINK));
    }

    #[tokio::test]
    async fn test_discover_resource_files_rejects_symlinked_resource() {
        let disk = with(&[]);
        let link = disk.at("root/my-skill/leak.md");
        symlink(disk.at("outside/secret.md"), link).unwrap();
        assert_eq!(documents(&one(load_root(&disk).await)), [""; 0]);
    }

    #[tokio::test]
    async fn test_discover_skips_symlinked_script() {
        let disk = with(&["scripts/safe.py"]);
        let evil = disk.write("outside/evil.py", "print('evil')");
        symlink(evil, disk.at("root/my-skill/scripts/leak.py")).unwrap();
        assert_eq!(scripts(&one(load_root(&disk).await)), ["scripts/safe.py"]);
    }

    #[tokio::test]
    async fn test_run_rejects_script_replaced_with_symlink() {
        use agent_framework_skills::{FileScriptCall, FileSkillsSource};

        let disk = with(&["scripts/run.py"]);
        let runner = async |_: FileScriptCall| -> String { panic!("the script runs") };
        let source = FileSkillsSource::new([disk.at("root")]).with_script_runner(runner);
        let skill = one(load(&source).await);
        let path = disk.at("root/my-skill/scripts/run.py");
        fs::remove_file(&path).unwrap();
        symlink(disk.write("outside/outside.py", "print('outside')"), path).unwrap();
        let script = skill.members().script("scripts/run.py").unwrap();
        let output = script.run(&skill, serde_json::Value::Null, ToolContext::default());
        assert!(refused(output.await).contains(LINK));
    }

    #[tokio::test]
    async fn test_discover_skips_symlinked_skill_directory() {
        let disk = with(&[]);
        let evil = disk.skill("outside/evil-skill");
        symlink(evil, disk.at("root/evil-skill")).unwrap();
        assert_eq!(skill_names(&load_root(&disk).await), ["my-skill"]);
    }

    #[tokio::test]
    async fn test_discover_skips_directory_with_symlinked_skill_file() {
        let disk = with(&[]);
        let evil = disk.skill("outside/evil-skill").join("SKILL.md");
        fs::create_dir(disk.at("root/evil-skill")).unwrap();
        symlink(evil, disk.at("root/evil-skill/SKILL.md")).unwrap();
        assert_eq!(skill_names(&load_root(&disk).await), ["my-skill"]);
    }

    #[tokio::test]
    async fn test_discover_keeps_nested_real_skill_directories() {
        let disk = with(&[]);
        disk.skill("root/group/nested-skill");
        symlink(disk.at("outside"), disk.at("root/linked")).unwrap();
        let expected = ["nested-skill", "my-skill"];
        assert_eq!(skill_names(&load_root(&disk).await), expected);
    }

    #[tokio::test]
    async fn test_configured_root_may_itself_be_a_link() {
        let disk = with(&["guide.md"]);
        let root = disk.at("linked-root");
        symlink(disk.at("root"), &root).unwrap();
        let source = agent_framework_skills::FileSkillsSource::new([&root]);
        let skill = one(load(&source).await);
        assert_eq!(skill.path(), root.join("my-skill"));
        assert_eq!(said(read(&skill, "guide.md").await), "safe");
    }
}

/// Python tests a junction, the link to a folder of Windows. Here it is a link to a folder.
mod test_junction_detection {
    use super::*;

    #[tokio::test]
    async fn test_junction_is_detected_and_excluded() {
        let disk = with(&[]);
        disk.write("outside/leak.py", "print('secret')");
        let folder = disk.at("root/my-skill");
        symlink(disk.at("outside"), folder.join("linked")).unwrap();
        let skill = one(load_root(&disk).await);
        assert_eq!(documents(&skill), [""; 0]);
        assert_eq!(scripts(&skill), [""; 0]);
        is_refused(&folder, &folder, folder.join("linked/secret.md"), LINK).await;
    }

    #[tokio::test]
    async fn test_junctioned_skill_directory_is_not_discovered() {
        let disk = with(&[]);
        disk.skill("outside/group/evil-skill");
        symlink(disk.at("outside/group"), disk.at("root/group")).unwrap();
        assert_eq!(skill_names(&load_root(&disk).await), ["my-skill"]);
    }
}

/// Changes the rights of a folder, which only Unix has in this form, and gives them back at the end of the test.
#[cfg(unix)]
struct Closed(PathBuf);

#[cfg(unix)]
impl Closed {
    fn new(folder: PathBuf, rights: u32) -> Self {
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(&folder, fs::Permissions::from_mode(rights)).unwrap();
        Self(folder)
    }
}

#[cfg(unix)]
impl Drop for Closed {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;

        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

/// The names of a folder with these rights can be read, but nothing about them.
#[cfg(unix)]
const ONLY_NAMES: u32 = 0o400;

#[cfg(unix)]
mod test_skill_discovery_fails_closed {
    use super::*;

    #[tokio::test]
    async fn test_entry_that_cannot_be_inspected_is_skipped() {
        let disk = with(&[]);
        let _closed = Closed::new(disk.at("root"), ONLY_NAMES);
        assert!(load_root(&disk).await.is_empty());
    }

    #[tokio::test]
    async fn test_skill_file_that_cannot_be_inspected_is_skipped() {
        let disk = with(&[]);
        disk.skill("root/other-skill");
        let _closed = Closed::new(disk.at("root/my-skill"), ONLY_NAMES);
        assert_eq!(skill_names(&load_root(&disk).await), ["other-skill"]);
    }
}

#[cfg(unix)]
mod test_discover_files_os_error_warning {
    use agent_framework_skills::FileSkillsSource;

    use super::super::load_with_logs;
    use super::*;

    /// A skill with a folder that nobody can list. Gives the skill and its one warning.
    fn load_closed(file: &str) -> (FileSkill, String) {
        let disk = with(&[file]);
        let _closed = Closed::new(disk.at("root/my-skill/closed"), 0);
        let (skills, logs) = load_with_logs(&FileSkillsSource::new([disk.at("root")]));
        let [log] = <[_; 1]>::try_from(logs).unwrap();
        (one(skills), log)
    }

    #[test]
    fn test_resource_discovery_warns_on_oserror() {
        let (skill, log) = load_closed("closed/guide.md");
        assert_eq!(documents(&skill), [""; 0]);
        assert!(log.starts_with("WARN Failed to list directory"), "{log}");
    }

    #[test]
    fn test_script_discovery_warns_on_oserror() {
        let (skill, log) = load_closed("closed/run.py");
        assert_eq!(scripts(&skill), [""; 0]);
        assert!(log.starts_with("WARN Failed to list directory"), "{log}");
    }
}

/// Python has a function for the text of two paths. Here the same rule decides if a script can be used.
mod test_is_path_within_directory {
    use super::*;

    #[tokio::test]
    async fn test_path_inside_directory() {
        let disk = with(&["sub/file.txt"]);
        let skill = disk.at("root/my-skill");
        source_of(&skill, &skill, skill.join("sub/file.txt"))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn test_path_outside_directory() {
        let disk = with(&[]);
        let skill = disk.at("root/my-skill");
        is_refused(&skill, &skill, disk.at("outside/secret.md"), OUTSIDE).await;
    }

    #[tokio::test]
    async fn test_path_is_directory_itself() {
        let disk = with(&[]);
        let skill = disk.at("root/my-skill");
        // It is inside, and it is no file.
        is_refused(&skill, &skill, skill.clone(), MISSING).await;
    }

    #[tokio::test]
    async fn test_similar_prefix_not_matched() {
        let disk = with(&[]);
        let evil = disk.write("root/my-skill-evil/file.txt", "evil");
        let skill = disk.at("root/my-skill");
        is_refused(&skill, &skill, evil, OUTSIDE).await;
    }
}

mod test_has_link_or_reparse_point_in_path_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_raises_when_path_not_relative() {
        let disk = with(&[]);
        let (root, other) = (disk.at("root"), disk.at("outside"));
        let script = FileSkillScript::new("file", other.join("secret.md")).unwrap();
        let error = script.within(&root, &other).unwrap_err();
        assert!(
            error.message().contains("must reside at or beneath"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn test_returns_false_for_empty_relative() {
        let disk = with(&["run.py"]);
        let folder = disk.at("root/my-skill");
        // The root and the folder of the skill are the same.
        source_of(&folder, &folder, folder.join("run.py"))
            .await
            .unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_fails_closed_when_path_cannot_be_inspected() {
        let disk = with(&["sub/run.py"]);
        let folder = disk.at("root/my-skill");
        let _closed = Closed::new(folder.join("sub"), ONLY_NAMES);
        is_refused(
            &folder,
            &folder,
            folder.join("sub/run.py"),
            "cannot be read",
        )
        .await;
    }
}

mod test_get_validated_resource_path {
    use super::*;

    #[tokio::test]
    async fn test_returns_valid_path() {
        let disk = with(&["doc.md"]);
        let skill = disk.at("root/my-skill");
        let source = source_of(&skill, &skill, skill.join("./doc.md")).await;
        assert_eq!(source.unwrap(), "safe");
    }

    #[test]
    fn test_rejects_relative_skill_dir() {
        let relative = Path::new("relative/path");
        let script = FileSkillScript::new("file", absolute("/skills/doc.md")).unwrap();
        let error = script.within(relative, relative).unwrap_err();
        assert_eq!(
            error.message(),
            "skill_dir must be an absolute path, got: 'relative/path'"
        );
    }

    #[tokio::test]
    async fn test_rejects_path_outside_skill_dir() {
        let disk = with(&[]);
        let skill = disk.at("root/my-skill");
        disk.write("root/secret.md", "secret");
        is_refused(&skill, &skill, skill.join("../secret.md"), OUTSIDE).await;
    }

    #[tokio::test]
    async fn test_rejects_nonexistent_file() {
        let disk = with(&[]);
        let skill = disk.at("root/my-skill");
        is_refused(&skill, &skill, skill.join("missing.md"), MISSING).await;
    }

    #[tokio::test]
    async fn test_rejects_symlink_in_path() {
        let disk = with(&[]);
        let skill = disk.at("root/my-skill");
        symlink(disk.at("outside"), skill.join("linked")).unwrap();
        is_refused(&skill, &skill, skill.join("linked/secret.md"), LINK).await;
    }
}

mod test_read_file_skill_resource_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_nonexistent_file_raises() {
        let disk = with(&["sub/missing.md"]);
        let skill = one(load_root(&disk).await);
        fs::remove_dir_all(disk.at("root/my-skill/sub")).unwrap();
        assert!(refused(read(&skill, "sub/missing.md").await).contains(MISSING));
    }
}
