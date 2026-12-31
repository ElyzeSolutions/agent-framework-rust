//! The complete prompt. The model reads it, so each letter counts.

use agent_framework_core::Instructions;
use agent_framework_skills::{InMemorySkillsSource, SkillsProvider};

use crate::{skill, turn};

async fn prompt(provider: SkillsProvider) -> String {
    let mut turn = turn(&provider).await;
    let Some(Instructions::Text(text)) = turn.instructions.pop() else {
        panic!("the prompt is a text");
    };
    text
}

#[tokio::test]
async fn the_usual_prompt_is_the_one_of_python() {
    let skills = [
        skill("travel", "Plans a \"trip\".", "Body"),
        skill("cooking", "Finds recipes.", "Body"),
    ];
    let expected = r#"You have access to skills containing domain-specific knowledge and capabilities.
Each skill provides specialized instructions, reference documents, and assets for specific tasks.

<available_skills>
  <skill>
    <name>cooking</name>
    <description>Finds recipes.</description>
  </skill>
  <skill>
    <name>travel</name>
    <description>Plans a &quot;trip&quot;.</description>
  </skill>
</available_skills>

When a task aligns with a skill's domain, follow these steps in exact order:
- Use `load_skill` to retrieve the skill's instructions.
- Follow the provided guidance.
- Use `read_skill_resource` to read any referenced resources, using the name exactly as listed
   (e.g. `"style-guide"` not `"style-guide.md"`, `"references/FAQ.md"` not `"FAQ.md"`).

- Use `run_skill_script` to run referenced scripts, using the name exactly as listed.
- Pass named script arguments inside `args` as a JSON object, including for inline scripts (e.g. `args: {"length": 24}`), not as top-level tool parameters.
- For file-based scripts that document CLI-style positional arguments, pass `args` as an array of strings (e.g. `args: ["input.docx", "--output", "result.idx"]`).

Only load what is needed, when it is needed."#;
    assert_eq!(prompt(SkillsProvider::new(skills)).await, expected);
}

#[tokio::test]
async fn braces_in_a_description_are_no_places() {
    let braces = skill("math", "Solves {x} and {skills} and {{y}}.", "Body");
    let usual = prompt(SkillsProvider::new([braces.clone()])).await;
    assert!(usual.contains("Solves {x} and {skills} and {{y}}."));
    let own = SkillsProvider::new([braces]).with_template("{{ {skills} }}");
    let own = prompt(own.unwrap()).await;
    assert!(own.starts_with("{   <skill>") && own.ends_with("</skill> }"));
    assert!(own.contains("Solves {x} and {skills} and {{y}}."));
}

#[test]
fn a_wrong_template_is_refused() {
    let missing = "must contain a '{skills}' placeholder.";
    let invalid = "is not a valid format string.";
    for (template, expected) in [
        ("{{skills}}", missing),
        ("", missing),
        ("{skills", invalid),
        ("{skills} }", invalid),
        ("{skills} {", invalid),
        ("{skills} {}", invalid),
        ("{skills!r}", invalid),
    ] {
        let provider = SkillsProvider::new([skill("a", "A.", "Body")]);
        let Err(error) = provider.with_template(template) else {
            panic!("the template is accepted: {template}");
        };
        assert!(error.message().contains(expected), "{template}: {error}");
    }
}

#[tokio::test]
async fn a_program_without_scripts_leaves_the_tool_and_its_hint_out() {
    let provider = || SkillsProvider::new([skill("a", "A.", "Body")]).without_scripts();
    let names: Vec<_> = turn(&provider()).await.tools;
    let names: Vec<_> = names.iter().map(|tool| tool.name().to_owned()).collect();
    assert_eq!(names, ["load_skill", "read_skill_resource"]);
    let prompt = prompt(provider()).await;
    assert!(prompt.contains("read_skill_resource"));
    assert!(!prompt.contains("run_skill_script"));
}

#[tokio::test]
async fn an_empty_id_gives_the_usual_id() {
    use agent_framework_core::ContextProvider;

    let provider = SkillsProvider::new([skill("a", "A.", "Body")]).with_id("");
    assert_eq!(provider.id(), "agent_skills");
}

/// The skills of a second source stand beside the first ones, and a name that is there already keeps its first skill.
#[tokio::test]
async fn more_skills_come_behind_the_ones_that_are_there() {
    let first = [skill("travel", "The first.", "Body")];
    let more = InMemorySkillsSource::new([
        skill("travel", "The second.", "Body"),
        skill("cooking", "Finds recipes.", "Body"),
    ]);
    let text = prompt(SkillsProvider::new(first).with_more_skills(more)).await;
    assert!(text.contains("The first."));
    assert!(text.contains("Finds recipes."));
    assert!(!text.contains("The second."));
}
