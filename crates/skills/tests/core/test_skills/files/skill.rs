//! The skill of a folder: its text, and how a name is found.

use agent_framework_core::types::Result;
use agent_framework_skills::{
    FileSkill, FileSkillScript, Skill, SkillMembers, SkillResource, SkillScript,
};

use super::super::support::{document, frontmatter};
use super::absolute;

const HEAD: &str = "---\nname: my-skill\n---\nBody";

/// A skill that is not on the disk.
fn skill_of(members: SkillMembers) -> FileSkill {
    FileSkill::new(frontmatter("example", "Example."), HEAD, "/skills", members)
}

fn script(name: &str) -> FileSkillScript {
    FileSkillScript::new(name, absolute(&format!("/skills/{name}"))).unwrap()
}

/// A skill with a document and a script for each name.
fn with_names(names: &[&str]) -> Result<FileSkill> {
    let mut members = SkillMembers::new();
    for name in names {
        members.add_resource(document(name, name))?;
        members.add_script(script(name))?;
    }
    Ok(skill_of(members))
}

/// The model can write a path in its own way.
pub async fn finds(asked: &str, name: &str) {
    let skill = with_names(&[name]).unwrap();
    let resource = skill.resource(asked).await.unwrap().unwrap();
    assert_eq!(resource.name(), name);
    let script = skill.script(asked).await.unwrap().unwrap();
    assert_eq!(script.name(), name);
}

mod test_file_based_skill_parsing {
    use super::super::super::support::content;
    use super::super::*;

    #[tokio::test]
    async fn test_content_contains_full_raw_file() {
        let disk = Disk::new();
        disk.skill_with("my-skill", "A test skill.", "Instructions here.");
        let expected = "---\nname: my-skill\ndescription: A test skill.\n---\nInstructions here.\n\n\
                        <available_resources />\n\n<available_scripts />";
        assert_eq!(&*content(&disk.load_one().await).await, expected);
    }

    #[tokio::test]
    async fn test_name_and_description_from_frontmatter() {
        let disk = Disk::new();
        disk.skill_with("my-skill", "Skill desc.", "Body");
        let skill = disk.load_one().await;
        assert_eq!(skill.frontmatter().name(), "my-skill");
        assert_eq!(skill.frontmatter().description(), "Skill desc.");
    }

    #[tokio::test]
    async fn test_path_set() {
        let disk = Disk::new();
        let folder = disk.skill("my-skill");
        assert_eq!(disk.load_one().await.path(), folder);
    }

    #[tokio::test]
    async fn test_resources_populated() {
        let disk = Disk::new();
        disk.skill("my-skill");
        disk.write("my-skill/references/doc.md", "content");
        assert_eq!(documents(&disk.load_one().await), ["references/doc.md"]);
    }
}

mod test_file_skill_name_collisions {
    use super::super::*;
    use super::*;

    #[test]
    fn test_constructor_rejects_names_differing_only_by_case() {
        for (one, two) in [("readme.md", "README.md"), ("refs/one.md", "REFS/ONE.md")] {
            for (first, second) in [(one, two), (two, one)] {
                let mut members = SkillMembers::new();
                members.add_resource(document(first, "data")).unwrap();
                let error = members.add_resource(document(second, "data")).unwrap_err();
                let expected = "resource names that differ only by case";
                assert!(error.message().contains(expected));

                members.add_script(script(first)).unwrap();
                let error = members.add_script(script(second)).unwrap_err();
                let expected = "script names that differ only by case";
                assert!(error.message().contains(expected));
            }
        }
    }

    #[tokio::test]
    async fn test_resource_and_script_names_are_checked_separately() {
        let mut members = SkillMembers::new();
        members.add_resource(document("run.py", "data")).unwrap();
        members.add_script(script("RUN.py")).unwrap();
        let skill = skill_of(members);
        let resource = skill.resource("RUN.PY").await.unwrap().unwrap();
        assert_eq!(resource.name(), "run.py");
        let script = skill.script("run.py").await.unwrap().unwrap();
        assert_eq!(script.name(), "RUN.py");
    }

    #[tokio::test]
    async fn test_unicode_names_with_distinct_lowercase_keys_remain_distinct() {
        for names in [["Σ.md", "ς.md"], ["straße.md", "strasse.md"]] {
            let skill = with_names(&names).unwrap();
            for name in names {
                let small = name.to_lowercase();
                let resource = skill.resource(&small).await.unwrap().unwrap();
                assert_eq!(resource.name(), name);
                let script = skill.script(&small).await.unwrap().unwrap();
                assert_eq!(script.name(), name);
            }
        }
    }

    #[tokio::test]
    async fn test_distinct_names_allow_case_insensitive_lookup() {
        let names = ["readme.md", "refs/one.md", "REFS/two.md"];
        let skill = with_names(&names).unwrap();
        for name in names {
            let large = name.to_uppercase();
            let resource = skill.resource(&large).await.unwrap().unwrap();
            assert_eq!(resource.name(), name);
            let script = skill.script(&large).await.unwrap().unwrap();
            assert_eq!(script.name(), name);
        }
    }

    #[test]
    fn test_filesystem_collision_skips_only_affected_skill() {
        let disk = Disk::new();
        disk.skill("bad");
        disk.skill("good");
        disk.write("bad/run.py", "1");
        disk.write("bad/RUN.py", "2");
        if fs::read(disk.at("bad/run.py")).unwrap() == b"2" {
            // The disk of a Mac sees one name here, so there is no collision.
            return;
        }
        let (skills, logs) = load_with_logs(&disk.source());
        assert_eq!(skill_names(&skills), ["good"]);
        assert_eq!(logs.len(), 1);
        assert!(logs[0].contains("Skill 'bad'"), "{logs:?}");
        assert!(logs[0].contains("differ only by case"), "{logs:?}");
    }
}

mod test_array_style_script_args {
    use super::super::super::support::content;
    use super::*;

    #[tokio::test]
    async fn test_file_skill_content_includes_scripts_block() {
        let mut members = SkillMembers::new();
        members.add_script(script("run.py")).unwrap();
        let expected = "---\nname: my-skill\n---\nBody\n\n<available_resources />\n\n<available_scripts>\n  \
            <script name=\"run.py\">\n    <parameters_schema>{\"items\": {\"type\": \"string\"}, \"type\": \"array\"}\
            </parameters_schema>\n  </script>\n</available_scripts>";
        assert_eq!(&*content(&skill_of(members)).await, expected);
    }

    #[tokio::test]
    async fn test_file_skill_content_no_scripts_emits_empty_block() {
        let content = content(&skill_of(SkillMembers::new())).await;
        assert!(content.contains("<available_resources />"));
        assert!(content.contains("<available_scripts />"));
    }

    #[tokio::test]
    async fn test_file_skill_content_includes_resources_block() {
        let mut members = SkillMembers::new();
        members.add_resource(document("ref-data", "data")).unwrap();
        let content = content(&skill_of(members)).await;
        assert!(content.contains("<available_resources>"));
        assert!(content.contains("<resource name=\"ref-data\"/>"));
    }
}

mod test_create_script_element {
    use super::super::super::support::content;
    use super::*;

    /// The text of the script in the skill.
    async fn element(script: FileSkillScript) -> String {
        let mut members = SkillMembers::new();
        members.add_script(script).unwrap();
        let content = content(&skill_of(members)).await;
        let (_, element) = content.split_once("<available_scripts>").unwrap();
        element.to_owned()
    }

    #[tokio::test]
    async fn test_name_only() {
        let element = element(script("run.py")).await;
        assert!(element.contains("name=\"run.py\""));
        assert!(element.contains("<parameters_schema>"));
        assert!(element.contains("\"type\": \"array\""));
    }

    #[tokio::test]
    async fn test_with_description() {
        let element = element(script("run.py").with_description("Execute script.")).await;
        assert!(element.contains("name=\"run.py\" description=\"Execute script.\""));
        assert!(element.contains("<parameters_schema>"));
    }

    #[tokio::test]
    async fn test_xml_escapes_name() {
        let element = element(script("script\"special")).await;
        assert!(element.contains("name=\"script&quot;special\""));
    }

    #[tokio::test]
    async fn test_xml_escapes_description() {
        let script = script("run.py").with_description("Uses <tags> & \"quotes\"");
        let element = element(script).await;
        assert!(element.contains("Uses &lt;tags&gt; &amp; &quot;quotes&quot;"));
    }

    #[tokio::test]
    async fn test_file_script_includes_array_parameters() {
        let element = element(script("run.py")).await;
        assert!(element.contains("\"items\": {\"type\": \"string\"}"));
        assert!(element.contains("\"type\": \"array\""));
    }
}

mod test_skill_spec_fields {
    use super::*;

    #[test]
    fn test_file_skill_spec_fields() {
        let mut fields = frontmatter("my-skill", "Test.");
        fields.license = Some("MIT".to_owned());
        fields
            .set_compatibility(Some("compat info".to_owned()))
            .unwrap();
        fields.allowed_tools = Some("tool1".to_owned());
        fields.metadata = Some([("key".to_owned(), "val".to_owned())].into());
        let skill = FileSkill::new(
            fields.clone(),
            HEAD,
            "/skills/my-skill",
            SkillMembers::new(),
        );
        assert_eq!(skill.frontmatter(), &fields);
    }
}
