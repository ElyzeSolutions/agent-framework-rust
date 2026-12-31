//! Arguments with a closed set of values.

use std::sync::Arc;

use agent_framework_core::Tool;
use serde_json::json;

use super::{argument_error, call, schema};

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
enum Category {
    Data,
    Security,
    Network,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Search {
    category: Category,
    issue: String,
}

fn check_search_schema(tool: &Tool) {
    assert_eq!(
        schema(tool),
        json!({
            "properties": {
                "category": {"enum": ["Data", "Security", "Network"], "type": "string"},
                "issue": {"type": "string"},
            },
            "required": ["category", "issue"],
            "type": "object",
        })
    );
}

#[tokio::test]
async fn test_tool_with_literal_type_parameter() {
    let tool = Tool::new(
        "search_flows",
        "Search flows by category.",
        async |input: Search| format!("{:?}: {}", input.category, input.issue),
    );
    check_search_schema(&tool);
    let arguments = json!({"category": "Data", "issue": "test issue"});
    assert_eq!(call(&tool, arguments).await.unwrap(), "Data: test issue");
}

#[tokio::test]
async fn test_tool_with_literal_type_in_class_method() {
    struct MyTools {
        separator: &'static str,
    }
    impl MyTools {
        fn search_flows(&self, input: &Search) -> String {
            format!("{:?}{}{}", input.category, self.separator, input.issue)
        }
    }
    let tools = Arc::new(MyTools { separator: ": " });
    let tool = Tool::new(
        "search_flows",
        "Search flows by category.",
        move |input: Search| {
            let tools = Arc::clone(&tools);
            async move { tools.search_flows(&input) }
        },
    );
    check_search_schema(&tool);
    let arguments = json!({"category": "Security", "issue": "test issue"});
    assert_eq!(
        call(&tool, arguments).await.unwrap(),
        "Security: test issue"
    );
}

#[tokio::test]
async fn test_tool_with_literal_int_type() {
    #[derive(serde::Deserialize)]
    #[serde(try_from = "i64")]
    struct Priority(i64);
    impl TryFrom<i64> for Priority {
        type Error = String;
        fn try_from(number: i64) -> Result<Self, String> {
            let is_known = (1..=3).contains(&number);
            is_known
                .then_some(Self(number))
                .ok_or_else(|| "no such priority".to_owned())
        }
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        #[schemars(with = "i64", extend("enum" = [1, 2, 3]))]
        priority: Priority,
        task: String,
    }
    let tool = Tool::new(
        "set_priority",
        "Set priority for a task.",
        async |input: Input| format!("Priority {}: {}", input.priority.0, input.task),
    );
    assert_eq!(
        schema(&tool),
        json!({
            "properties": {
                "priority": {"enum": [1, 2, 3], "type": "integer"},
                "task": {"type": "string"},
            },
            "required": ["priority", "task"],
            "type": "object",
        })
    );
    let arguments = json!({"priority": 1, "task": "important task"});
    assert_eq!(
        call(&tool, arguments).await.unwrap(),
        "Priority 1: important task"
    );
    let error = argument_error(&tool, json!({"priority": 4, "task": ""})).await;
    assert!(error.contains("no such priority"), "{error}");
}

#[tokio::test]
async fn test_tool_with_literal_and_annotated() {
    #[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
    #[schemars(inline)]
    enum Letter {
        A,
        B,
        C,
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        /// The category to assign
        category: Letter,
        name: String,
    }
    let tool = Tool::new("categorize", "Categorize an item.", async |input: Input| {
        format!("{:?}: {}", input.category, input.name)
    });
    let category = &schema(&tool)["properties"]["category"];
    assert_eq!(category["enum"], json!(["A", "B", "C"]));
    assert_eq!(category["description"], "The category to assign");
    let arguments = json!({"category": "A", "name": "test"});
    assert_eq!(call(&tool, arguments).await.unwrap(), "A: test");
    for letter in ["B", "C"] {
        let arguments = json!({"category": letter, "name": "test"});
        assert_eq!(
            call(&tool, arguments).await.unwrap(),
            format!("{letter}: test")
        );
    }
}
