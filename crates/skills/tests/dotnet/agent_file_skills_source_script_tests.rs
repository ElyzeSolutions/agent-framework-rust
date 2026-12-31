//! `AgentFileSkillsSourceScriptTests`: where a script can be.

use agent_framework_skills::{Skill, SkillScript};

use crate::disk::{Disk, load, one};

#[tokio::test]
async fn get_skills_async_deep_script_discovered_with_higher_depth_async() {
    const SCRIPT: &str = "f1/f2/f3/run.py";
    let disk = Disk::new();
    disk.skill("nested-script-skill");
    disk.write(&format!("nested-script-skill/{SCRIPT}"), "print('nested')");
    let skill = one(load(&disk.source().with_search_depth(5).unwrap()).await);
    let script = skill.script(SCRIPT).await.unwrap().unwrap();
    assert_eq!(script.name(), SCRIPT);
}
