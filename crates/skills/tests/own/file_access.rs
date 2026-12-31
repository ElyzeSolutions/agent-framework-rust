//! Somebody changes the files of a skill at a bad moment.

use std::fs;
use std::path::Path;

use agent_framework_core::ToolContext;
use agent_framework_skills::{
    FileSkill, FileSkillScript, FileSkillsSource, Skill, SkillsSource, SkillsSourceContext,
};

use crate::text;

fn write_skill(folder: &Path, name: &str) {
    fs::create_dir_all(folder.join("docs")).unwrap();
    let head = format!("---\nname: {name}\ndescription: A skill.\n---\nBody");
    fs::write(folder.join("SKILL.md"), head).unwrap();
    fs::write(folder.join("docs/guide.md"), "safe").unwrap();
}

async fn load(root: &Path) -> FileSkill {
    let source = FileSkillsSource::new([root]);
    let context = SkillsSourceContext::default();
    let skills = source.skills(&context).await.unwrap();
    skills[0].as_file_skill().unwrap().clone()
}

#[tokio::test]
async fn a_change_of_a_document_is_in_the_next_read() {
    let disk = tempfile::tempdir().unwrap();
    write_skill(&disk.path().join("my-skill"), "my-skill");
    let skill = load(disk.path()).await;
    let guide = skill.resource("docs/guide.md").await.unwrap().unwrap();
    fs::write(disk.path().join("my-skill/docs/guide.md"), "one\r\ntwo").unwrap();
    let output = guide.read(ToolContext::default()).await.unwrap();
    assert_eq!(text(&output), "one\ntwo");
}

#[tokio::test]
async fn a_script_without_a_folder_can_still_give_its_code() {
    let disk = tempfile::tempdir().unwrap();
    let path = disk.path().join("run.py");
    fs::write(&path, "print('hi')").unwrap();
    let script = FileSkillScript::new("run.py", &path).unwrap();
    assert_eq!(script.source().await.unwrap(), "print('hi')");
    fs::remove_file(path).unwrap();
    script.source().await.unwrap_err();
}

/// Windows has no pipe in a folder. The exchange of a folder is in `windows_access.rs` for it, because an open folder stops it there.
#[cfg(unix)]
mod unix {
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use agent_framework_core::ToolError;
    use agent_framework_testkit::symlink;

    use super::*;

    /// Another thread exchanges the folder of the documents with a link to a secret one, as fast as it can. A check of the path before the
    /// file is opened by its path loses this race. Each read here must give the safe text or an error.
    #[tokio::test]
    async fn an_exchanged_folder_never_shows_a_file_outside() {
        let disk = tempfile::tempdir().unwrap();
        let skill_folder = disk.path().join("root/my-skill");
        write_skill(&skill_folder, "my-skill");
        fs::create_dir(disk.path().join("secret")).unwrap();
        fs::write(disk.path().join("secret/guide.md"), "secret").unwrap();
        let skill = load(&disk.path().join("root")).await;
        let guide = skill.resource("docs/guide.md").await.unwrap().unwrap();

        let is_done = Arc::new(AtomicBool::new(false));
        let (docs, away) = (skill_folder.join("docs"), disk.path().join("away"));
        let secret = disk.path().join("secret");
        let attacker = std::thread::spawn({
            let is_done = Arc::clone(&is_done);
            move || {
                while !is_done.load(Ordering::Relaxed) {
                    fs::rename(&docs, &away).unwrap();
                    symlink(&secret, &docs).unwrap();
                    fs::remove_file(&docs).unwrap();
                    fs::rename(&away, &docs).unwrap();
                }
            }
        });
        let mut reads = 0;
        for _ in 0..3000 {
            if let Ok(output) = guide.read(ToolContext::default()).await {
                assert_eq!(text(&output), "safe");
                reads += 1;
            }
        }
        is_done.store(true, Ordering::Relaxed);
        attacker.join().unwrap();
        assert!(reads > 0, "no read was between two exchanges");
    }

    /// A pipe has no end. Opening it in the usual way waits for a writer.
    #[tokio::test]
    async fn a_pipe_is_no_file_and_nobody_waits_for_it() {
        let disk = tempfile::tempdir().unwrap();
        write_skill(&disk.path().join("my-skill"), "my-skill");
        let guide_path = disk.path().join("my-skill/docs/guide.md");
        let skill = load(disk.path()).await;
        let guide = skill.resource("docs/guide.md").await.unwrap().unwrap();
        fs::remove_file(&guide_path).unwrap();
        assert!(
            Command::new("mkfifo")
                .arg(&guide_path)
                .status()
                .unwrap()
                .success()
        );

        let read = guide.read(ToolContext::default());
        let output = tokio::time::timeout(Duration::from_secs(5), read).await;
        let Err(ToolError::Failed(error)) = output.unwrap() else {
            panic!("a pipe is read");
        };
        assert!(error.message().contains("not found"), "{error}");
        let skill = load(disk.path()).await;
        assert_eq!(skill.members().resources().len(), 0);
    }
}
