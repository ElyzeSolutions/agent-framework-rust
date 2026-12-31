use std::collections::BTreeMap;

use agent_framework_core::Tool;
use agent_framework_core::types::ErrorKind;
use agent_framework_foundry::tools::{
    A2aAgent, AzureAiSearch, BingCustomSearch, BingGrounding, BingSettings, CodeInterpreter,
    ComputerUse, FileSearch, HostedMcpServer, ImageGeneration, McpApproval, MemorySearch,
    UserLocation, WebSearch, browser_automation_preview, computer, fabric, sharepoint,
};
use serde_json::{Value, json};

use crate::foundry::sent_tool;
use crate::requests::map;

/// The service gets the tool as it was made.
fn check(tool: impl Into<Tool>, expected: Value) {
    let tool = tool.into();
    assert_eq!(Value::Object(tool.to_json()), expected);
    assert_eq!(sent_tool(tool).unwrap(), expected);
}

fn mcp(name: &str) -> HostedMcpServer {
    HostedMcpServer {
        name: name.into(),
        ..HostedMcpServer::default()
    }
}

fn files(ids: &[&str]) -> Tool {
    let file_ids = ids.iter().map(|id| (*id).into()).collect();
    let tool = CodeInterpreter {
        file_ids,
        ..CodeInterpreter::default()
    };
    tool.try_into().unwrap()
}

fn stores(ids: &[&str]) -> FileSearch {
    FileSearch {
        vector_store_ids: ids.iter().map(|id| (*id).to_owned()).collect(),
        ..FileSearch::default()
    }
}

fn no_stores() {
    let error = Tool::try_from(stores(&[])).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("vector_store_ids"), "{error}");
}

fn place(city: &str, country: &str) -> UserLocation {
    UserLocation {
        city: Some(city.into()),
        country: Some(country.into()),
        ..UserLocation::default()
    }
}

#[test]
fn test_web_search_tool_with_location() {
    let location = UserLocation {
        region: Some("WA".into()),
        timezone: Some("America/Los_Angeles".into()),
        ..place("Seattle", "US")
    };
    let tool = WebSearch {
        user_location: Some(location),
        ..WebSearch::default()
    };
    let location = json!({
        "type": "approximate",
        "city": "Seattle",
        "country": "US",
        "region": "WA",
        "timezone": "America/Los_Angeles",
    });
    check(
        tool,
        json!({"type": "web_search", "user_location": location}),
    );
}

#[test]
fn test_code_interpreter_tool_variations() {
    let plain = json!({"type": "code_interpreter", "container": {"type": "auto"}});
    check(files(&[]), plain);
    let container = json!({"type": "auto", "file_ids": ["file1", "file2"]});
    let with_files = json!({"type": "code_interpreter", "container": container});
    check(files(&["file1", "file2"]), with_files);
}

#[test]
fn test_hosted_file_search_tool_validation() {
    no_stores();
    let tool = Tool::try_from(stores(&["vs_123"])).unwrap();
    check(
        tool,
        json!({"type": "file_search", "vector_store_ids": ["vs_123"]}),
    );
}

#[test]
fn test_get_code_interpreter_tool() {
    let expected = json!({"type": "code_interpreter", "container": {"type": "auto"}});
    check(files(&[]), expected);
}

#[test]
fn test_get_code_interpreter_tool_with_file_ids() {
    let container = json!({"type": "auto", "file_ids": ["file-abc123"]});
    let expected = json!({"type": "code_interpreter", "container": container});
    check(files(&["file-abc123"]), expected);
}

#[test]
fn test_get_file_search_tool() {
    let tool = FileSearch {
        max_num_results: Some(5),
        ranking_options: Some(map(json!({"score_threshold": 0.5}))),
        filters: Some(map(json!({"type": "eq", "key": "k", "value": "v"}))),
        ..stores(&["vs_abc123"])
    };
    let expected = json!({
        "type": "file_search",
        "vector_store_ids": ["vs_abc123"],
        "max_num_results": 5,
        "ranking_options": {"score_threshold": 0.5},
        "filters": {"type": "eq", "key": "k", "value": "v"},
    });
    check(Tool::try_from(tool).unwrap(), expected);
}

#[test]
fn test_get_file_search_tool_requires_vector_store_ids() {
    no_stores();
}

#[test]
fn test_get_web_search_tool() {
    check(WebSearch::default(), json!({"type": "web_search"}));
}

#[test]
fn test_get_web_search_tool_with_location() {
    let tool = WebSearch {
        user_location: Some(place("Seattle", "US")),
        search_context_size: Some("high".into()),
        ..WebSearch::default()
    };
    let location = json!({"type": "approximate", "city": "Seattle", "country": "US"});
    let expected = json!({
        "type": "web_search",
        "user_location": location,
        "search_context_size": "high",
    });
    check(tool, expected);
}

#[test]
fn test_get_web_search_tool_allowed_domains() {
    let tool = WebSearch {
        allowed_domains: vec!["example.com".into()],
        ..WebSearch::default()
    };
    let filters = json!({"allowed_domains": ["example.com"]});
    check(tool, json!({"type": "web_search", "filters": filters}));
}

#[test]
fn test_get_web_search_tool_custom_search_configuration() {
    let custom = json!({"connection_id": "c", "instance_name": "i"});
    let tool = WebSearch {
        custom_search_configuration: Some(map(custom.clone())),
        ..WebSearch::default()
    };
    let expected = json!({"type": "web_search", "custom_search_configuration": custom});
    check(tool, expected);
}

#[test]
fn test_get_image_generation_tool() {
    check(
        ImageGeneration::default(),
        json!({"type": "image_generation"}),
    );
    let tool = ImageGeneration {
        model: Some("gpt-image-1".into()),
        size: Some("1024x1024".into()),
        output_format: Some("png".into()),
        quality: Some("high".into()),
        background: Some("opaque".into()),
        partial_images: Some(0),
        moderation: Some("low".into()),
        output_compression: Some(80),
        ..ImageGeneration::default()
    };
    let expected = json!({
        "type": "image_generation",
        "model": "gpt-image-1",
        "size": "1024x1024",
        "output_format": "png",
        "quality": "high",
        "background": "opaque",
        "partial_images": 0,
        "moderation": "low",
        "output_compression": 80,
    });
    check(tool, expected);
}

#[test]
fn test_get_mcp_tool() {
    let tool = HostedMcpServer {
        url: Some("https://mcp.example.com".into()),
        ..mcp("my_mcp")
    };
    let expected = json!({
        "type": "mcp",
        "server_label": "my_mcp",
        "server_url": "https://mcp.example.com",
    });
    check(Tool::try_from(tool).unwrap(), expected);
}

#[test]
fn test_get_mcp_tool_with_connection_id() {
    let tool = HostedMcpServer {
        project_connection_id: Some("conn_abc123".into()),
        description: Some("GitHub MCP via Foundry".into()),
        ..mcp("github_mcp")
    };
    let expected = json!({
        "type": "mcp",
        "server_label": "github_mcp",
        "server_description": "GitHub MCP via Foundry",
        "project_connection_id": "conn_abc123",
    });
    check(Tool::try_from(tool).unwrap(), expected);
}

#[test]
fn test_get_mcp_tool_merges_both_approval_lists() {
    let tool = HostedMcpServer {
        url: Some("https://mcp.example".into()),
        approval: Some(McpApproval::Tools {
            always: vec!["dangerous_tool".into()],
            never: vec!["safe_tool".into()],
        }),
        ..mcp("MCP")
    };
    let expected = json!({
        "always": {"tool_names": ["dangerous_tool"]},
        "never": {"tool_names": ["safe_tool"]},
    });
    let tool = sent_tool(tool.try_into().unwrap()).unwrap();
    assert_eq!(tool["require_approval"], expected);
}

#[test]
fn test_get_mcp_tool_with_project_connection_id() {
    let tool = HostedMcpServer {
        project_connection_id: Some("conn-123".into()),
        allowed_tools: Some(vec!["search_docs".into()]),
        ..mcp("Docs MCP")
    };
    let expected = json!({
        "type": "mcp",
        "server_label": "Docs_MCP",
        "project_connection_id": "conn-123",
        "allowed_tools": ["search_docs"],
    });
    check(Tool::try_from(tool).unwrap(), expected);
}

#[test]
fn test_get_mcp_tool_preserves_allowed_tools_in_request() {
    let headers = json!({"Authorization": "Bearer test-token"});
    for allowed in [None, Some(vec![]), Some(vec!["read_only".to_owned()])] {
        for (url, connection) in [
            (Some("https://mcp.example"), None),
            (None, Some("conn-123")),
            (Some("https://mcp.example"), Some("conn-123")),
        ] {
            let tool = HostedMcpServer {
                url: url.map(str::to_owned),
                project_connection_id: connection.map(str::to_owned),
                allowed_tools: allowed.clone(),
                headers: BTreeMap::from([("Authorization".into(), "Bearer test-token".into())]),
                approval: Some(McpApproval::Never),
                ..mcp("Docs MCP")
            };
            assert!(!format!("{tool:?}").contains("test-token"));
            let mut expected = json!({
                "type": "mcp",
                "server_label": "Docs_MCP",
                "require_approval": "never",
            });
            if let Some(url) = url {
                expected["server_url"] = url.into();
            }
            match connection {
                Some(id) => expected["project_connection_id"] = id.into(),
                None => expected["headers"] = headers.clone(),
            }
            if let Some(allowed) = &allowed {
                expected["allowed_tools"] = json!(allowed);
            }
            check(Tool::try_from(tool).unwrap(), expected);
        }
    }
}

#[test]
fn test_get_mcp_tool_requires_url_or_project_connection_id() {
    let empty = HostedMcpServer {
        url: Some(String::new()),
        ..mcp("x")
    };
    for tool in [mcp("x"), empty] {
        let error = Tool::try_from(tool).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let text = "requires either 'url' or 'project_connection_id'";
        assert!(error.message().contains(text), "{error}");
    }
}

#[test]
fn test_get_azure_ai_search_tool() {
    let tool = AzureAiSearch {
        connection_id: "conn-1".into(),
        index_name: "my-index".into(),
        query_type: Some("vector_semantic_hybrid".into()),
        top_k: Some(5),
        filter: Some("category eq 'docs'".into()),
        ..AzureAiSearch::default()
    };
    let index = json!({
        "project_connection_id": "conn-1",
        "index_name": "my-index",
        "query_type": "vector_semantic_hybrid",
        "top_k": 5,
        "filter": "category eq 'docs'",
    });
    let expected = json!({"type": "azure_ai_search", "azure_ai_search": {"indexes": [index]}});
    check(tool, expected);
}

#[test]
fn test_get_sharepoint_tool() {
    let connections = json!([{"project_connection_id": "sp-conn"}]);
    let expected = json!({
        "type": "sharepoint_grounding_preview",
        "sharepoint_grounding_preview": {"project_connections": connections},
    });
    check(sharepoint("sp-conn"), expected);
}

#[test]
fn test_get_fabric_tool() {
    let connections = json!([{"project_connection_id": "fab-conn"}]);
    let expected = json!({
        "type": "fabric_dataagent_preview",
        "fabric_dataagent_preview": {"project_connections": connections},
    });
    check(fabric("fab-conn"), expected);
}

#[test]
fn test_get_memory_search_tool() {
    let tool = MemorySearch {
        memory_store_name: "store-1".into(),
        scope: "{{$userId}}".into(),
        update_delay: Some(600),
        ..MemorySearch::default()
    };
    let expected = json!({
        "type": "memory_search_preview",
        "memory_store_name": "store-1",
        "scope": "{{$userId}}",
        "update_delay": 600,
    });
    check(tool, expected);
}

#[test]
fn test_get_computer_use_tool() {
    let tool = ComputerUse {
        environment: "browser".into(),
        display_width: 1920,
        display_height: 1080,
        ..ComputerUse::default()
    };
    let expected = json!({
        "type": "computer_use_preview",
        "environment": "browser",
        "display_width": 1920,
        "display_height": 1080,
    });
    check(tool, expected);
}

#[test]
fn test_get_computer_tool_uses_non_preview_sdk_model() {
    check(computer(), json!({"type": "computer"}));
}

#[test]
fn test_get_browser_automation_tool() {
    let connection = json!({"project_connection_id": "playwright-conn"});
    let expected = json!({
        "type": "browser_automation_preview",
        "browser_automation_preview": {"connection": connection},
    });
    check(browser_automation_preview("playwright-conn"), expected);
}

#[test]
fn test_get_bing_custom_search_tool() {
    let tool = BingCustomSearch {
        connection_id: "bing-conn".into(),
        instance_name: "my-custom-config".into(),
        settings: BingSettings {
            market: Some("en-US".into()),
            count: Some(10),
            ..BingSettings::default()
        },
    };
    let configuration = json!({
        "project_connection_id": "bing-conn",
        "instance_name": "my-custom-config",
        "market": "en-US",
        "count": 10,
    });
    let expected = json!({
        "type": "bing_custom_search_preview",
        "bing_custom_search_preview": {"search_configurations": [configuration]},
    });
    check(tool, expected);
}

#[test]
fn test_get_bing_grounding_tool() {
    let tool = BingGrounding {
        connection_id: "bing-conn".into(),
        settings: BingSettings {
            market: Some("en-US".into()),
            set_lang: Some("en".into()),
            count: Some(10),
            freshness: Some("Day".into()),
            ..BingSettings::default()
        },
    };
    let configuration = json!({
        "project_connection_id": "bing-conn",
        "market": "en-US",
        "set_lang": "en",
        "count": 10,
        "freshness": "Day",
    });
    let expected = json!({
        "type": "bing_grounding",
        "bing_grounding": {"search_configurations": [configuration]},
    });
    check(tool, expected);
}

#[test]
fn test_get_a2a_tool() {
    let tool = A2aAgent {
        base_url: Some("https://agent.example.com".into()),
        agent_card_path: Some("/.well-known/agent-card.json".into()),
        project_connection_id: Some("a2a-conn".into()),
        ..A2aAgent::default()
    };
    let expected = json!({
        "type": "a2a_preview",
        "base_url": "https://agent.example.com",
        "agent_card_path": "/.well-known/agent-card.json",
        "project_connection_id": "a2a-conn",
    });
    check(tool, expected);
}
