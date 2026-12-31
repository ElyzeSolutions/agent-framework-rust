//! Lists of tools and bundles.

use agent_framework_core::{IntoTools, Tool, ToolRunner};
use serde_json::json;

use super::{Nothing, map};

fn tool(name: &str) -> Tool {
    Tool::new(name, format!("{name} tool"), async |_: Nothing| "ok")
}

/// A type of the program that holds tools.
struct ToolBundle<T>(Vec<T>);

impl<T: IntoTools> IntoTools for ToolBundle<T> {
    fn into_tools(self) -> Vec<Tool> {
        self.0.into_tools()
    }
}

fn assert_same(found: &[Tool], expected: &[&Tool]) {
    assert_eq!(found.len(), expected.len());
    assert!(
        found
            .iter()
            .zip(expected)
            .all(|(one, other)| one.is_same(other))
    );
}

#[test]
fn test_normalize_tools_flattens_tool_collection_wrapper() {
    let (a, b) = (tool("inner_a"), tool("inner_b"));
    let tools = vec![ToolBundle(vec![a.clone(), b.clone()])].into_tools();
    assert_same(&tools, &[&a, &b]);
}

#[test]
fn test_normalize_tools_combines_bundle_with_individual_tools() {
    let (bundled, standalone) = (tool("bundled"), tool("standalone"));
    let tools = (ToolBundle(vec![bundled.clone()]), standalone.clone()).into_tools();
    assert_same(&tools, &[&bundled, &standalone]);
}

#[test]
fn test_normalize_tools_flattens_nested_bundles() {
    let inner = tool("deep");
    let tools = [ToolBundle(vec![ToolBundle(vec![inner.clone()])])].into_tools();
    assert_same(&tools, &[&inner]);
}

#[test]
fn test_normalize_tools_bundle_only_form() {
    let (a, b) = (tool("a"), tool("b"));
    let tools = ToolBundle(vec![a.clone(), b.clone()]).into_tools();
    assert_same(&tools, &[&a, &b]);
}

/// The JSON of a tool of the service stays one tool, also when it has a field `tools`.
#[test]
fn test_normalize_tools_does_not_flatten_known_tool_types() {
    async fn plain(_: Nothing) -> i64 {
        1
    }
    let known = tool("ft");
    let json =
        map(json!({"type": "code_interpreter", "container": {"type": "auto"}, "tools": [1, 2]}));
    let tools = (known.clone(), json.clone(), Tool::new("plain", "", plain)).into_tools();
    assert_eq!(tools.len(), 3);
    assert!(tools[0].is_same(&known));
    let ToolRunner::Service(kept) = tools[1].runner() else {
        panic!("the service runs this tool");
    };
    assert_eq!(**kept, json);
    assert!(matches!(tools[2].runner(), ToolRunner::Local(_)));
}
