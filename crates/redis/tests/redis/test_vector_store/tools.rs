//! The search as a tool for a model.

use agent_framework_core::{Tool, ToolContext, ToolError};
use agent_framework_types::JsonMap;
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{Filter, Param, ParamType};
use serde_json::{Value, json};

use crate::records::{Embedder, STORAGES, Table, last, map, params, query, ready};

fn tool(table: Table, text: Param) -> Tool {
    let filter = Filter::eq("enabled", true).and(Filter::eq("text", text));
    let table = table.with_embedder(Embedder::new([1.0, 0.0]));
    SearchTool::<JsonMap>::new(table)
        .filter(filter)
        .build()
        .unwrap()
}

async fn call(tool: &Tool, arguments: Value) -> Result<(), ToolError> {
    let answer = tool.invoke(map(arguments), ToolContext::default()).await;
    answer.map(drop)
}

#[tokio::test]
async fn test_search_tool_resolves_and_prunes_params() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let text = Param::new("text", ParamType::Text.or_null());
        let tool = tool(table, text.default_value(Value::Null).omit_if_null());
        let arguments = json!({ "query": "query", "text": null });
        call(&tool, arguments).await.unwrap();
        assert!(query(&fake).contains("@enabled:{true}"));
        assert!(!query(&fake).contains("@content"));
        let arguments = json!({ "query": "query", "text": "a|b" });
        call(&tool, arguments).await.unwrap();
        assert!(query(&fake).contains("@content:{$p0}"));
        let params = params(&last(&fake, "FT.SEARCH"));
        assert!(params.contains(&("p0".to_owned(), b"a|b".to_vec())));
    }
}

#[tokio::test]
async fn test_search_tool_params_without_defaults() {
    for storage in STORAGES {
        for is_required in [false, true] {
            let (fake, table) = ready(storage).await;
            let text = Param::new("text", ParamType::Text);
            let text = if is_required { text.required() } else { text };
            let tool = tool(table, text);
            let arguments = json!({ "query": "query", "text": "a|b" });
            call(&tool, arguments).await.unwrap();
            let query = || query(&fake);
            assert!(query().contains("@enabled:{true}"));
            assert!(query().contains("@content:{$p0}"));
            fake.forget_commands();
            let answer = call(&tool, json!({ "query": "query" })).await;
            if is_required {
                let error = answer.unwrap_err();
                assert!(matches!(error, ToolError::InvalidArguments(_)));
                assert!(format!("{error:?}").contains("text"), "{error:?}");
                assert_eq!(fake.texts(""), Vec::<String>::new());
            } else {
                answer.unwrap();
                assert!(query().contains("@enabled:{true}"));
                assert!(!query().contains("@content"));
            }
        }
    }
}
