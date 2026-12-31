//! The same border on Windows. A junction is a link that needs no special right.
#![cfg(windows)]

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::ToolContext;
use agent_framework_core::types::Content;
use agent_framework_skills::{FileSkillsSource, SkillResource, SkillsSource, SkillsSourceContext};

fn junction(link: &Path, target: &Path) {
    let mut command = Command::new("cmd");
    command.args(["/C", "mklink", "/J"]).arg(link).arg(target);
    assert!(command.output().unwrap().status.success());
}

/// A reader that holds the folder stops a rename, but only for a moment.
fn rename_soon(from: &Path, to: &Path) {
    assert!((0..1_000_000).any(|_| fs::rename(from, to).is_ok()));
}

/// A skill with the document `docs/guide.md`, and a secret folder beside it with a file of the same name.
async fn guide(disk: &Path) -> Arc<dyn SkillResource> {
    let docs = disk.join("root/my-skill/docs");
    fs::create_dir_all(&docs).unwrap();
    fs::create_dir(disk.join("secret")).unwrap();
    let head = "---\nname: my-skill\ndescription: A skill.\n---\nBody";
    fs::write(disk.join("root/my-skill/SKILL.md"), head).unwrap();
    fs::write(docs.join("guide.md"), "safe").unwrap();
    fs::write(disk.join("secret/guide.md"), "secret").unwrap();
    let source = FileSkillsSource::new([disk.join("root")]);
    let skills = source.skills(&SkillsSourceContext::default()).await;
    let resource = skills.unwrap()[0].resource("docs/guide.md").await;
    resource.unwrap().unwrap()
}

#[tokio::test]
async fn a_junction_that_comes_later_is_refused() {
    let disk = tempfile::tempdir().unwrap();
    let guide = guide(disk.path()).await;
    let docs = disk.path().join("root/my-skill/docs");
    fs::rename(&docs, disk.path().join("away")).unwrap();
    junction(&docs, &disk.path().join("secret"));
    let error = guide.read(ToolContext::default()).await.unwrap_err();
    assert!(format!("{error:?}").contains("symbolic link"), "{error:?}");
}

/// Another thread exchanges the folder with a junction to the secret one, as often as Windows lets it.
#[tokio::test]
async fn an_exchanged_folder_never_shows_a_file_outside() {
    let disk = tempfile::tempdir().unwrap();
    let guide = guide(disk.path()).await;
    let docs = disk.path().join("root/my-skill/docs");
    let (away, other) = (disk.path().join("away"), disk.path().join("other"));
    junction(&other, &disk.path().join("secret"));
    let is_done = Arc::new(AtomicBool::new(false));
    let attacker = std::thread::spawn({
        let is_done = Arc::clone(&is_done);
        move || {
            while !is_done.load(Ordering::Relaxed) {
                // A reader holds the folder sometimes. Then the exchange fails, and the next round tries again.
                if fs::rename(&docs, &away).is_ok() {
                    rename_soon(&other, &docs);
                    rename_soon(&docs, &other);
                    rename_soon(&away, &docs);
                }
            }
        }
    });
    let mut reads = 0;
    for _ in 0..3000 {
        if let Ok(output) = guide.read(ToolContext::default()).await {
            assert_eq!(output, [Content::text("safe")]);
            reads += 1;
        }
    }
    is_done.store(true, Ordering::Relaxed);
    attacker.join().unwrap();
    assert!(reads > 0, "no read was between two exchanges");
}
