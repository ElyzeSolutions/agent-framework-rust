use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, SKILL_CONTEXT_NAME_KEY, UnloadSkillsCompactionStrategy,
};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, FunctionCall, JsonMap, Message};
use agent_framework_core::{ToolContext, ToolError};
use serde_json::{Value, json};

use crate::support::{
    REJECTED_KEY, compact, hidden, model, named_call, result, skill_result, unload_result, user,
};

fn strategy() -> AgentTriggeredCompactionStrategy {
    AgentTriggeredCompactionStrategy::new(UnloadSkillsCompactionStrategy::new()).unwrap()
}

fn load(skill: &str) -> Vec<Message> {
    let id = format!("load-{skill}");
    let text = format!("{skill} instructions");
    vec![
        named_call(&id, "load_skill", json!({"skill_name": skill})),
        skill_result(&id, skill, &text),
    ]
}

fn unload(skills: &[&str]) -> Vec<Message> {
    vec![
        named_call("unload", "unload_skill", json!({"skill_name": skills})),
        unload_result("unload", skills),
    ]
}

fn load_call() -> Content {
    Content::function_call("load-pdf", "load_skill", r#"{"skill_name":"pdf"}"#)
}

fn loaded() -> Content {
    Content::function_result("load-pdf", "pdf instructions")
        .with_property(SKILL_CONTEXT_NAME_KEY, "pdf")
}

/// Unloads after these messages. Gives the answer of the strategy and the hidden messages.
async fn after(messages: Vec<Vec<Message>>) -> (bool, Vec<bool>) {
    let mut list = MessageList::from(messages.concat());
    let changed = compact(&strategy(), &mut list).await;
    (changed, hidden(&list))
}

#[tokio::test]
async fn test_unload_skills_compaction_removes_named_skill_only() {
    let (changed, hidden) = after(vec![
        vec![user("work")],
        load("pdf"),
        load("excel"),
        unload(&["pdf"]),
    ])
    .await;
    assert!(changed);
    assert_eq!(hidden, [false, true, true, false, false, false, false]);
}

#[tokio::test]
async fn test_unload_skills_compaction_removes_multiple_named_skills() {
    let messages = vec![
        load("pdf"),
        load("excel"),
        load("word"),
        unload(&["pdf", "excel"]),
    ];
    let (changed, hidden) = after(messages).await;
    assert!(changed);
    assert_eq!(hidden, [true, true, true, true, false, false, false, false]);
}

#[test]
fn test_unload_skills_tool_describes_skill_name_parameter() {
    let strategy = strategy();
    let spec = strategy.tool().spec();
    assert_eq!(
        spec.parameters["properties"]["skill_name"]["description"],
        "The name of a skill to unload, a list of skill names to unload, or omit to unload all loaded skills."
    );
    assert!(spec.description.contains("Call this tool by itself"));
    assert!(spec.description.contains("do not call it in parallel"));
}

#[tokio::test]
async fn test_unload_skills_tool_rejects_malformed_skill_names() {
    // Python has one more case with bytes. JSON has no bytes.
    for (name, text) in [
        (
            json!(123),
            "skill_name must be a string, a sequence of strings, or None.",
        ),
        (json!([123]), "skill_name must contain only strings."),
        (json!(["pdf", 123]), "skill_name must contain only strings."),
    ] {
        let arguments = JsonMap::from_iter([("skill_name".to_owned(), name)]);
        let answer = strategy()
            .tool()
            .invoke(arguments, ToolContext::default())
            .await;
        let Err(ToolError::InvalidArguments(error)) = answer else {
            panic!("the name has a wrong type")
        };
        assert_eq!(error.path, "skill_name");
        assert_eq!(error.detail, text);
    }
}

#[tokio::test]
async fn test_unload_skills_compaction_empty_name_removes_all_skill_context() {
    let resource = vec![
        named_call(
            "resource",
            "read_skill_resource",
            json!({"skill_name": "excel", "resource_name": "reference"}),
        ),
        skill_result("resource", "excel", "excel reference"),
    ];
    let unload_all = vec![
        named_call("unload-all", "unload_skill", json!({"skill_name": "   "})),
        unload_result("unload-all", &[]),
    ];
    let (changed, hidden) = after(vec![load("pdf"), resource, unload_all]).await;
    assert!(changed);
    assert_eq!(hidden, [true, true, true, true, false, false]);
}

#[tokio::test]
async fn test_unload_skills_compaction_preserves_script_results_and_mixed_groups() {
    let search = Content::function_call("search", "search", r#"{"query":"pdf"}"#);
    let mixed = vec![
        model(vec![load_call(), search]),
        Message::tool(vec![
            loaded(),
            Content::function_result("search", "search result"),
        ]),
    ];
    let script = vec![
        named_call(
            "run-pdf",
            "run_skill_script",
            json!({"skill_name": "pdf", "script_name": "convert"}),
        ),
        result("run-pdf", "converted.pdf"),
    ];
    let (changed, hidden) = after(vec![mixed, script, unload(&["pdf"])]).await;
    assert!(!changed);
    assert_eq!(hidden, [false; 6]);
}

#[tokio::test]
async fn test_unload_skills_compaction_preserves_group_with_hosted_tool_call() {
    let shell = Content::shell_call("shell-1", ["echo hi"]);
    let mixed = vec![
        model(vec![load_call(), shell]),
        Message::tool(vec![loaded()]),
    ];
    let (changed, hidden) = after(vec![mixed, unload(&["pdf"])]).await;
    assert!(!changed);
    assert_eq!(hidden, [false; 4]);
}

#[tokio::test]
async fn test_unload_skills_compaction_preserves_group_with_search_tool_call() {
    let search = Content::search_call("search-1", "web_search", r#"{"query":"pdf"}"#);
    let found = Content::search_result("search-1", "web_search", "search result");
    let mixed = vec![
        model(vec![load_call(), search]),
        Message::tool(vec![loaded(), found]),
    ];
    let (changed, hidden) = after(vec![mixed, unload(&["pdf"])]).await;
    assert!(!changed);
    assert_eq!(hidden, [false; 4]);
}

#[tokio::test]
async fn test_unload_skills_compaction_preserves_reused_id_group_with_unresolved_call() {
    let call = |id: &str, skill: &str| {
        let arguments = json!({"skill_name": skill}).to_string();
        Content::from(FunctionCall {
            id: Some(id.to_owned()),
            ..FunctionCall::new("shared", "load_skill", arguments)
        })
    };
    let mut only = Content::function_result("shared", "pdf instructions")
        .with_property(SKILL_CONTEXT_NAME_KEY, "pdf");
    only.as_function_result_mut().unwrap().id = Some("load-pdf".to_owned());
    let group = vec![
        model(vec![call("load-pdf", "pdf"), call("load-excel", "excel")]),
        Message::tool(vec![only]),
    ];
    let (changed, hidden) = after(vec![group, unload(&[])]).await;
    assert!(!changed);
    assert_eq!(hidden, [false; 4]);
}

#[tokio::test]
async fn test_unload_skills_preserves_groups_without_successful_provenance() {
    let cases: [(Value, Option<&str>); 5] = [
        (json!({}), None),
        (json!({SKILL_CONTEXT_NAME_KEY: ""}), None),
        (json!({SKILL_CONTEXT_NAME_KEY: 123}), None),
        (json!({SKILL_CONTEXT_NAME_KEY: "pdf"}), Some("Load failed.")),
        (
            json!({SKILL_CONTEXT_NAME_KEY: "pdf", REJECTED_KEY: true}),
            None,
        ),
    ];
    for (properties, exception) in cases {
        let mut answer = Content::function_result("load-pdf", "pdf instructions");
        answer.additional_properties = properties.as_object().cloned().unwrap();
        answer.as_function_result_mut().unwrap().exception = exception.map(str::to_owned);
        let group = vec![
            user("work"),
            model(vec![load_call()]),
            Message::tool(vec![answer]),
        ];
        let (changed, hidden) = after(vec![group, unload(&[])]).await;
        assert!(!changed);
        assert_eq!(hidden, [false; 5]);
    }
}
