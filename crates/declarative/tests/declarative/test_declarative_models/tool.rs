//! Tools, their bindings and approvals.

use agent_framework_declarative::{
    ApprovalMode, Binding, FileSearch, McpServerDefinition, Record, ToolDefinition, ToolKind,
};

use crate::support::{read, text};

fn tool(name: &str, description: &str, kind: ToolKind) -> ToolDefinition {
    ToolDefinition {
        name: text(name),
        description: text(description),
        kind,
        ..ToolDefinition::default()
    }
}

fn texts(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|&text| text.to_owned()).collect()
}

mod test_binding {
    use super::*;

    fn binding() -> Binding {
        Binding {
            name: text("arg1"),
            input: text("value1"),
        }
    }

    #[test]
    fn test_binding_creation() {
        assert_eq!(
            (binding().name, binding().input),
            (text("arg1"), text("value1"))
        );
    }

    #[test]
    fn test_binding_from_dict() {
        let found = read!(Binding, {"name": "arg1", "input": "value1"});
        assert_eq!(found, binding());
    }
}

mod test_function_tool {
    use super::*;

    fn expected() -> ToolDefinition {
        let kind = ToolKind::Function {
            parameters: None,
            strict: false,
        };
        tool("my_function", "A test function", kind)
    }

    #[test]
    fn test_function_tool_creation() {
        assert_eq!(expected().kind.name(), "function");
    }

    #[test]
    fn test_function_tool_from_dict() {
        let found = read!(ToolDefinition, {
            "name": "my_function", "description": "A test function", "kind": "function", "strict": false,
        });
        assert_eq!(found, expected());
    }

    #[test]
    fn test_function_tool_with_dict_bindings() {
        let found = read!(ToolDefinition, {
            "name": "calculate",
            "kind": "function",
            "description": "Calculate something",
            "bindings": {"x": "input.x", "y": "input.y", "operation": "input.op"},
        });
        let binding = |name, input| Binding {
            name: text(name),
            input: text(input),
        };
        assert_eq!(found.name, text("calculate"));
        assert_eq!(found.bindings.len(), 3);
        for expected in [
            binding("x", "input.x"),
            binding("y", "input.y"),
            binding("operation", "input.op"),
        ] {
            assert!(found.bindings.contains(&expected), "{expected:?}");
        }
    }
}

mod test_custom_tool {
    use super::*;

    fn expected() -> ToolDefinition {
        let kind = ToolKind::Custom {
            connection: None,
            options: Record::new().with("endpoint", "https://tool.example.com"),
        };
        tool("custom_tool", "A custom tool", kind)
    }

    #[test]
    fn test_custom_tool_creation() {
        assert_eq!(expected().kind.name(), "custom");
    }

    #[test]
    fn test_custom_tool_from_dict() {
        let found = read!(ToolDefinition, {
            "name": "custom_tool",
            "description": "A custom tool",
            "kind": "custom",
            "options": {"endpoint": "https://tool.example.com"},
        });
        assert_eq!(found, expected());
    }
}

mod test_web_search_tool {
    use super::*;

    fn expected() -> ToolDefinition {
        let kind = ToolKind::WebSearch {
            connection: None,
            options: Record::from(&serde_json::from_str(r#"{"maxResults": 10}"#).unwrap()),
        };
        tool("web_search", "Search the web", kind)
    }

    #[test]
    fn test_web_search_tool_creation() {
        assert_eq!(expected().kind.name(), "web_search");
    }

    #[test]
    fn test_web_search_tool_from_dict() {
        let found = read!(ToolDefinition, {
            "name": "web_search",
            "description": "Search the web",
            "kind": "web_search",
            "options": {"maxResults": 10},
        });
        assert_eq!(found, expected());
    }
}

mod test_file_search_tool {
    use super::*;

    fn expected() -> ToolDefinition {
        let kind = ToolKind::FileSearch(FileSearch {
            vector_store_ids: texts(&["vs1", "vs2"]),
            ..FileSearch::default()
        });
        tool("file_search", "Search files", kind)
    }

    #[test]
    fn test_file_search_tool_creation() {
        assert_eq!(expected().kind.name(), "file_search");
    }

    #[test]
    fn test_file_search_tool_from_dict() {
        let found = read!(ToolDefinition, {
            "name": "file_search",
            "description": "Search files",
            "kind": "file_search",
            "vectorStoreIds": ["vs1", "vs2"],
        });
        assert_eq!(found, expected());
    }
}

mod test_mcp_server_approval_mode {
    use super::*;

    fn specify() -> ApprovalMode {
        ApprovalMode::Specify {
            always: texts(&["tool1"]),
            never: texts(&["tool2"]),
        }
    }

    #[test]
    fn test_always_approval_mode() {
        assert_eq!(ApprovalMode::Always.name(), "always");
    }

    #[test]
    fn test_always_approval_mode_from_dict() {
        assert_eq!(
            read!(ApprovalMode, {"kind": "always"}),
            ApprovalMode::Always
        );
    }

    #[test]
    fn test_never_approval_mode() {
        assert_eq!(ApprovalMode::Never.name(), "never");
    }

    #[test]
    fn test_never_approval_mode_from_dict() {
        assert_eq!(read!(ApprovalMode, {"kind": "never"}), ApprovalMode::Never);
    }

    #[test]
    fn test_specify_approval_mode() {
        assert_eq!(specify().name(), "specify");
    }

    #[test]
    fn test_specify_approval_mode_from_dict() {
        let found = read!(ApprovalMode, {
            "kind": "specify",
            "alwaysRequireApprovalTools": ["tool1"],
            "neverRequireApprovalTools": ["tool2"],
        });
        assert_eq!(found, specify());
    }
}

mod test_mcp_tool {
    use super::*;

    fn expected(approval_mode: Option<ApprovalMode>) -> ToolDefinition {
        let kind = ToolKind::Mcp(McpServerDefinition {
            server_name: text("test-server"),
            approval_mode,
            ..McpServerDefinition::default()
        });
        tool("mcp_tool", "An MCP tool", kind)
    }

    #[test]
    fn test_mcp_tool_creation() {
        assert_eq!(expected(None).kind.name(), "mcp");
    }

    #[test]
    fn test_mcp_tool_from_dict() {
        let found = read!(ToolDefinition, {
            "name": "mcp_tool",
            "description": "An MCP tool",
            "kind": "mcp",
            "serverName": "test-server",
            "approvalMode": {"kind": "always"},
        });
        assert_eq!(found, expected(Some(ApprovalMode::Always)));
    }

    #[test]
    fn test_mcp_tool_with_simplified_approval_mode() {
        let found = read!(ToolDefinition, {
            "name": "mcp_tool",
            "description": "An MCP tool",
            "kind": "mcp",
            "serverName": "test-server",
            "approvalMode": "always",
        });
        assert_eq!(found, expected(Some(ApprovalMode::Always)));
    }

    #[test]
    fn test_mcp_tool_approval_mode_equivalence() {
        let short =
            read!(ToolDefinition, {"name": "mcp_tool", "kind": "mcp", "approvalMode": "never"});
        let full = read!(ToolDefinition, {
            "name": "mcp_tool", "kind": "mcp", "approvalMode": {"kind": "never"},
        });
        assert_eq!(short, full);
        let ToolKind::Mcp(server) = full.kind else {
            panic!("another kind")
        };
        assert_eq!(server.approval_mode, Some(ApprovalMode::Never));
    }
}

mod test_open_api_tool {
    use super::*;

    fn expected() -> ToolDefinition {
        let kind = ToolKind::OpenApi {
            connection: None,
            specification: text("https://api.example.com/openapi.json"),
        };
        tool("openapi_tool", "An OpenAPI tool", kind)
    }

    #[test]
    fn test_openapi_tool_creation() {
        assert_eq!(expected().kind.name(), "openapi");
    }

    #[test]
    fn test_openapi_tool_from_dict() {
        let found = read!(ToolDefinition, {
            "name": "openapi_tool",
            "description": "An OpenAPI tool",
            "kind": "openapi",
            "specification": "https://api.example.com/openapi.json",
        });
        assert_eq!(found, expected());
    }
}

mod test_code_interpreter_tool {
    use super::*;

    fn expected() -> ToolDefinition {
        let kind = ToolKind::CodeInterpreter {
            file_ids: texts(&["file1", "file2"]),
        };
        tool("code_interpreter", "Execute code", kind)
    }

    #[test]
    fn test_code_interpreter_tool_creation() {
        assert_eq!(expected().kind.name(), "code_interpreter");
    }

    #[test]
    fn test_code_interpreter_tool_from_dict() {
        let found = read!(ToolDefinition, {
            "name": "code_interpreter",
            "description": "Execute code",
            "kind": "code_interpreter",
            "fileIds": ["file1", "file2"],
        });
        assert_eq!(found, expected());
    }
}
