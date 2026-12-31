//! `AgentInlineSkillContentBuilderTests`: the exact elements that name the resources and the scripts.

use agent_framework_core::types::Content;
use agent_framework_core::{BoxFuture, ToolContext, ToolError};
use agent_framework_skills::{
    InlineSkillResource, Skill, SkillFrontmatter, SkillMembers, SkillScript, skill_text,
};
use serde_json::{Value, json};

use crate::support::resource;

/// A script with any description and any schema.
struct FakeScript {
    name: &'static str,
    description: Option<&'static str>,
    schema: Option<Value>,
}

impl SkillScript for FakeScript {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> Option<&str> {
        self.description
    }

    fn parameters_schema(&self) -> Option<&Value> {
        self.schema.as_ref()
    }

    fn run<'a>(
        &'a self,
        _: &'a dyn Skill,
        _: Value,
        _: ToolContext,
    ) -> BoxFuture<'a, Result<Vec<Content>, ToolError>> {
        Box::pin(std::future::ready(Ok(Vec::new())))
    }
}

/// The text of a skill with these resources and scripts.
fn build(
    resources: impl IntoIterator<Item = InlineSkillResource>,
    script: Option<FakeScript>,
) -> String {
    let mut members = SkillMembers::new();
    for resource in resources {
        members.add_resource(resource).unwrap();
    }
    if let Some(script) = script {
        members.add_script(script).unwrap();
    }
    let frontmatter = SkillFrontmatter::new("my-skill", "A skill.").unwrap();
    skill_text(&frontmatter, "Instructions.", &members)
}

/// The list of scripts with this one script.
fn script_block(
    name: &'static str,
    description: Option<&'static str>,
    schema: Option<Value>,
) -> String {
    let text = build(
        [],
        Some(FakeScript {
            name,
            description,
            schema,
        }),
    );
    let block = text.split_once("<available_scripts>\n").unwrap().1;
    let block = block.strip_suffix("\n</available_scripts>").unwrap();
    block.to_owned()
}

#[test]
fn build_resources_only_emits_resource_entries_and_self_closing_scripts() {
    let config = resource("config").with_description("A described resource.");
    let content = build([config, resource("table")], None);
    let expected = "<available_resources>\n  \
        <resource name=\"config\" description=\"A described resource.\"/>\n  \
        <resource name=\"table\"/>\n</available_resources>\n\n<available_scripts />";
    assert!(content.ends_with(expected), "{content}");
}

#[test]
fn build_scripts_only_emits_self_closing_resources_and_scripts_block() {
    let script = FakeScript {
        name: "run",
        description: None,
        schema: Some(json!({"type": "object"})),
    };
    let content = build([], Some(script));
    let start = "<available_resources />\n\n<available_scripts>\n  <script name=\"run\">\n";
    assert!(content.contains(start), "{content}");
    assert!(content.ends_with("  </script>\n</available_scripts>"));
}

#[test]
fn build_multiple_resources_renders_all_in_registration_order() {
    // Not in the order of the alphabet.
    let content = build(["first", "second", "third", "a-last"].map(resource), None);
    let names = content.split("<resource name=\"").skip(1);
    let names: Vec<_> = names.map(|rest| rest.split_once('"').unwrap().0).collect();
    assert_eq!(names, ["first", "second", "third", "a-last"]);
}

#[test]
fn build_resource_name_with_special_characters_is_xml_escaped() {
    let content = build([resource("a<b>&\"c")], None);
    assert!(content.contains("<resource name=\"a&lt;b&gt;&amp;&quot;c\"/>"));
}

#[test]
fn build_available_resources_block_resource_with_empty_description_omits_description_attribute() {
    let content = build([resource("config").with_description("")], None);
    assert!(content.contains("<resource name=\"config\"/>"));
    assert!(!content.contains("description="));
}

#[test]
fn build_available_scripts_block_script_name_with_special_characters_is_xml_escaped() {
    let block = script_block("a<b>&\"c", None, None);
    assert_eq!(block, "  <script name=\"a&lt;b&gt;&amp;&quot;c\"/>");
}

#[test]
fn build_available_scripts_block_script_with_empty_description_omits_description_attribute() {
    let block = script_block("deploy", Some(""), None);
    assert_eq!(block, "  <script name=\"deploy\"/>");
}

#[test]
fn build_available_scripts_block_script_without_schema_uses_self_closing_script() {
    let block = script_block("no-params", None, None);
    assert_eq!(block, "  <script name=\"no-params\"/>");
}

#[test]
fn build_available_scripts_block_script_with_description_emits_description_attribute() {
    let block = script_block("deploy", Some("Deploy the app."), None);
    let expected = "  <script name=\"deploy\" description=\"Deploy the app.\"/>";
    assert_eq!(block, expected);
}

#[test]
fn build_available_scripts_block_script_with_description_and_schema_emits_description_attribute() {
    let schema = json!({"type": "object"});
    let block = script_block("search", Some("Search something."), Some(schema));
    let start =
        "  <script name=\"search\" description=\"Search something.\">\n    <parameters_schema>";
    assert!(block.starts_with(start), "{block}");
}

#[test]
fn build_available_scripts_block_script_with_schema_wraps_schema_in_parameters_schema_element() {
    let schema = json!({"type": "object", "properties": {"query": {"type": "string"}}});
    let block = script_block("search", None, Some(schema.clone()));
    let inside = block.strip_prefix("  <script name=\"search\">\n    <parameters_schema>");
    let inside = inside
        .unwrap()
        .strip_suffix("</parameters_schema>\n  </script>");
    // The quotes are not escaped, so the text is still JSON.
    let inside: Value = serde_json::from_str(inside.unwrap()).unwrap();
    assert_eq!(inside, schema);
}
