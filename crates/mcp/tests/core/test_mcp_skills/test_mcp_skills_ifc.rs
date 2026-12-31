//! A source without marks of security leaves the results as they are.

use agent_framework_core::types::JsonMap;
use agent_framework_skills::{
    FileSkill, InMemorySkillsSource, InlineSkill, InlineSkillResource, Skill, SkillFrontmatter,
    SkillMembers,
};
use serde_json::{Value, json};
use std::sync::Arc;

use super::support::{INDEX, SKILL, SKILL_MD, index, server, skill_entry, source, text, tools};
use crate::support::{find, run};

/// The name of the skill is only for compaction. Nothing else may be on the result.
fn check_plain(properties: &JsonMap) {
    let known = |key: &String| key == agent_framework_skills::SKILL_CONTEXT_NAME;
    assert!(properties.keys().all(known), "{properties:?}");
}

async fn call(tools: &[agent_framework_core::Tool], name: &str, arguments: Value) -> String {
    let contents = run(find(tools, name), arguments).await.unwrap();
    for content in &contents {
        check_plain(&content.additional_properties);
    }
    crate::support::text(&contents)
}

#[tokio::test]
async fn test_plain_mcp_source_remains_unlabeled() {
    let mut document = text(SKILL_MD);
    document["_meta"] = json!({"ifc": {"integrity": "trusted", "confidentiality": "private"}});
    let fake = server([(INDEX, index(json!([skill_entry()]))), (SKILL, document)]);
    let tools = tools(source(&fake)).await;
    let answer = call(
        &tools,
        "load_skill",
        json!({"skill_name": "unit-converter"}),
    )
    .await;
    assert_eq!(answer, SKILL_MD);
}

#[tokio::test]
async fn test_local_inline_and_file_skill_outputs_remain_unchanged() {
    let facts = |name: &str| SkillFrontmatter::new(name, "A test skill.").unwrap();
    let document = |text: &str| InlineSkillResource::text("reference.md", text).unwrap();
    let inline = InlineSkill::new(facts("inline-skill"), "Inline instructions.");
    let inline = inline.with_resource(document("inline resource")).unwrap();
    let mut members = SkillMembers::new();
    members.add_resource(document("file resource")).unwrap();
    let file = FileSkill::new(
        facts("file-skill"),
        "# File instructions",
        "file-skill",
        members,
    );
    let skills: [Arc<dyn Skill>; 2] = [Arc::new(inline), Arc::new(file)];
    let tools = tools(InMemorySkillsSource::new(skills.clone())).await;
    for (skill, expected) in skills.iter().zip(["inline resource", "file resource"]) {
        let name = skill.frontmatter().name();
        let answer = call(&tools, "load_skill", json!({"skill_name": name})).await;
        assert_eq!(answer, &*skill.content().await.unwrap());
        let arguments = json!({"skill_name": name, "resource_name": "reference.md"});
        assert_eq!(
            call(&tools, "read_skill_resource", arguments).await,
            expected
        );
    }
}
