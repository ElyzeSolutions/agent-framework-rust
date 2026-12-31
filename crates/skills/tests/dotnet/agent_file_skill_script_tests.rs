//! `AgentFileSkillScriptTests`: the text of a skill in a folder.

use agent_framework_skills::{FileSkill, FileSkillScript, Skill, SkillFrontmatter, SkillMembers};

use crate::support::resource;

async fn content(resources: &[&str], scripts: &[&str]) -> String {
    let mut members = SkillMembers::new();
    for name in resources {
        members.add_resource(resource(name)).unwrap();
    }
    let folder = std::env::temp_dir().join("my-skill");
    for name in scripts {
        let script = FileSkillScript::new(*name, folder.join(name)).unwrap();
        members.add_script(script).unwrap();
    }
    let frontmatter = SkillFrontmatter::new("my-skill", "A skill").unwrap();
    let skill = FileSkill::new(frontmatter, "Original content", folder, members);
    skill.content().await.unwrap().to_string()
}

#[tokio::test]
async fn content_with_resources_appends_resource_entries_async() {
    let expected = "Original content\n\n\
        <available_resources>\n  <resource name=\"reference\"/>\n  <resource name=\"table\"/>\n</available_resources>\n\n\
        <available_scripts />";
    assert_eq!(content(&["reference", "table"], &[]).await, expected);
}

#[tokio::test]
async fn content_with_scripts_appends_per_script_entries_async() {
    let text = content(&[], &["build", "deploy"]).await;
    let start = "Original content\n\n<available_resources />\n\n<available_scripts>\n  <script name=\"build\">\n";
    assert!(text.starts_with(start), "{text}");
    assert!(text.contains("\n  <script name=\"deploy\">\n"));
    assert!(text.ends_with("\n</available_scripts>"));
}

#[tokio::test]
async fn content_with_resources_and_scripts_appends_resources_before_scripts_async() {
    let text = content(&["reference"], &["build"]).await;
    let resources = text.find("<available_resources>").unwrap();
    let scripts = text.find("<available_scripts>").unwrap();
    assert!(resources < scripts);
}
