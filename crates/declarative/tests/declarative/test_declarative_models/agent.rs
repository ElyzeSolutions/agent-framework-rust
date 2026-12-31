//! Agents, models, templates, resources and manifests.

use agent_framework_declarative::{
    AgentDefinition, AgentManifest, ConnectionKind, EnvironmentVariable, Format, ModelDefinition,
    ModelOptions, Parser, ProtocolVersion, Record, Resource, ResourceKind, Template,
};

use crate::support::{read, text};

mod test_model_options {
    use super::*;

    fn expected() -> ModelOptions {
        ModelOptions {
            temperature: Some(0.7),
            max_output_tokens: Some(1000),
            top_p: Some(0.9),
            ..ModelOptions::default()
        }
    }

    #[test]
    fn test_model_options_creation() {
        assert_eq!(expected().max_output_tokens, Some(1000));
    }

    #[test]
    fn test_model_options_from_dict() {
        let found = read!(ModelOptions, {"temperature": 0.7, "maxOutputTokens": 1000, "topP": 0.9});
        assert_eq!(found, expected());
    }
}

mod test_model {
    use super::*;

    fn expected() -> ModelDefinition {
        ModelDefinition {
            id: text("gpt-4"),
            provider: text("openai"),
            ..ModelDefinition::default()
        }
    }

    #[test]
    fn test_model_creation() {
        assert_eq!(
            (expected().id, expected().provider),
            (text("gpt-4"), text("openai"))
        );
    }

    #[test]
    fn test_model_from_dict() {
        let found = read!(ModelDefinition, {"id": "gpt-4", "provider": "openai"});
        assert_eq!(found, expected());
    }

    #[test]
    fn test_model_with_connection() {
        let found = read!(ModelDefinition, {
            "id": "gpt-4", "connection": {"kind": "reference", "name": "my-connection"},
        });
        assert_eq!(found.id, text("gpt-4"));
        let expected = ConnectionKind::Reference {
            name: text("my-connection"),
            target: None,
        };
        assert_eq!(found.connection.unwrap().kind, expected);
    }
}

mod test_format {
    use super::*;

    #[test]
    fn test_format_creation() {
        let format = Format {
            kind: text("json"),
            strict: true,
            options: Record::new().with("type", "object"),
        };
        assert_eq!((format.kind, format.strict), (text("json"), true));
    }

    #[test]
    fn test_format_from_dict() {
        let found = read!(Format, {"kind": "json", "strict": false, "options": {"type": "object"}});
        let expected = Format {
            kind: text("json"),
            strict: false,
            options: Record::new().with("type", "object"),
        };
        assert_eq!(found, expected);
    }
}

mod test_parser {
    use super::*;

    fn expected() -> Parser {
        Parser {
            kind: text("json"),
            options: Record::new().with("strict", true),
        }
    }

    #[test]
    fn test_parser_creation() {
        assert_eq!(expected().kind, text("json"));
    }

    #[test]
    fn test_parser_from_dict() {
        let found = read!(Parser, {"kind": "json", "options": {"strict": true}});
        assert_eq!(found, expected());
    }
}

mod test_template {
    use super::*;

    fn expected() -> Template {
        Template {
            format: Some(Format {
                kind: text("text"),
                ..Format::default()
            }),
            parser: Some(Parser {
                kind: text("text"),
                ..Parser::default()
            }),
        }
    }

    #[test]
    fn test_template_creation() {
        assert!(expected().format.is_some() && expected().parser.is_some());
    }

    #[test]
    fn test_template_from_dict() {
        let found = read!(Template, {"format": {"kind": "text"}, "parser": {"kind": "text"}});
        assert_eq!(found, expected());
    }
}

mod test_agent_definition {
    use super::*;

    fn expected() -> AgentDefinition {
        AgentDefinition {
            name: text("test-agent"),
            description: text("A test agent"),
            ..AgentDefinition::default()
        }
    }

    #[test]
    fn test_agent_definition_creation() {
        assert!(!expected().is_prompt());
    }

    #[test]
    fn test_agent_definition_from_dict() {
        let found = read!(AgentDefinition, {"name": "test-agent", "description": "A test agent"});
        assert_eq!(found, expected());
    }
}

mod test_prompt_agent {
    use super::*;

    fn agent() -> AgentDefinition {
        AgentDefinition {
            kind: text("Prompt"),
            name: text("prompt-agent"),
            description: text("A prompt-based agent"),
            instructions: text("You are a helpful assistant"),
            ..AgentDefinition::default()
        }
    }

    #[test]
    fn test_prompt_agent_creation() {
        assert!(agent().is_prompt());
        assert_eq!(agent().instructions, text("You are a helpful assistant"));
    }

    #[test]
    fn test_prompt_agent_from_dict() {
        let found = read!(AgentDefinition, {
            "name": "prompt-agent",
            "description": "A prompt-based agent",
            "instructions": "You are a helpful assistant",
            "kind": "Prompt",
            "model": {"id": "gpt-4"},
        });
        let model = ModelDefinition {
            id: text("gpt-4"),
            ..ModelDefinition::default()
        };
        let expected = AgentDefinition {
            model: Some(model),
            ..agent()
        };
        assert_eq!(found, expected);
    }

    #[test]
    fn test_prompt_agent_with_tools() {
        let found = read!(AgentDefinition, {
            "name": "prompt-agent",
            "kind": "Prompt",
            "tools": [{"name": "search", "kind": "web_search"}, {"name": "calc", "kind": "function"}],
        });
        let kinds: Vec<_> = found.tools.iter().map(|tool| tool.kind.name()).collect();
        assert_eq!(kinds, ["web_search", "function"]);
    }
}

fn resource(name: &str, kind: ResourceKind) -> Resource {
    Resource {
        name: text(name),
        kind,
    }
}

fn model(id: &str) -> ResourceKind {
    ResourceKind::Model { id: text(id) }
}

fn tool(id: &str) -> ResourceKind {
    ResourceKind::Tool {
        id: text(id),
        options: Record::new(),
    }
}

mod test_resource {
    use super::*;

    fn expected() -> Resource {
        resource("test-resource", ResourceKind::Other("Resource".to_owned()))
    }

    #[test]
    fn test_resource_creation() {
        assert_eq!(expected().kind.name(), "Resource");
    }

    #[test]
    fn test_resource_from_dict() {
        let found = read!(Resource, {"name": "test-resource", "kind": "Resource"});
        assert_eq!(found, expected());
    }
}

mod test_model_resource {
    use super::*;

    #[test]
    fn test_model_resource_creation() {
        assert_eq!(resource("my-model", model("gpt-4")).kind.name(), "model");
    }

    #[test]
    fn test_model_resource_from_dict() {
        let found = read!(Resource, {"name": "my-model", "kind": "model", "id": "gpt-4"});
        assert_eq!(found, resource("my-model", model("gpt-4")));
    }
}

mod test_tool_resource {
    use super::*;

    #[test]
    fn test_tool_resource_creation() {
        assert_eq!(resource("my-tool", tool("search-tool")).kind.name(), "tool");
    }

    #[test]
    fn test_tool_resource_from_dict() {
        let found = read!(Resource, {"name": "my-tool", "kind": "tool", "id": "search-tool"});
        assert_eq!(found, resource("my-tool", tool("search-tool")));
    }
}

mod test_protocol_version_record {
    use super::*;

    fn expected() -> ProtocolVersion {
        ProtocolVersion {
            protocol: text("mcp"),
            version: text("1.0.0"),
        }
    }

    #[test]
    fn test_protocol_version_record_creation() {
        assert_eq!(expected().version, text("1.0.0"));
    }

    #[test]
    fn test_protocol_version_record_from_dict() {
        let found = read!(ProtocolVersion, {"protocol": "mcp", "version": "1.0.0"});
        assert_eq!(found, expected());
    }
}

mod test_environment_variable {
    use super::*;

    fn expected() -> EnvironmentVariable {
        EnvironmentVariable {
            name: text("API_KEY"),
            value: Some("secret123".into()),
        }
    }

    #[test]
    fn test_environment_variable_creation() {
        assert!(!format!("{:?}", expected()).contains("secret123"));
    }

    #[test]
    fn test_environment_variable_from_dict() {
        let found = read!(EnvironmentVariable, {"name": "API_KEY", "value": "secret123"});
        assert_eq!(found, expected());
    }
}

mod test_agent_manifest {
    use super::*;

    #[test]
    fn test_agent_manifest_creation() {
        let manifest = AgentManifest {
            name: text("my-agent-manifest"),
            description: text("A test manifest"),
            ..AgentManifest::default()
        };
        assert_eq!(manifest.name, text("my-agent-manifest"));
        assert_eq!(manifest.template, AgentDefinition::default());
    }

    #[test]
    fn test_agent_manifest_from_dict() {
        let found = read!(AgentManifest, {
            "name": "my-agent-manifest", "description": "A test manifest",
        });
        assert_eq!(found.name, text("my-agent-manifest"));
    }

    #[test]
    fn test_agent_manifest_with_resources() {
        let found = read!(AgentManifest, {
            "name": "my-agent-manifest",
            "resources": [
                {"name": "model1", "kind": "model", "id": "gpt-4"},
                {"name": "tool1", "kind": "tool", "id": "search-tool"},
            ],
        });
        let expected = [
            resource("model1", model("gpt-4")),
            resource("tool1", tool("search-tool")),
        ];
        assert_eq!(found.resources, expected);
    }

    #[test]
    fn test_agent_manifest_complete() {
        let found = read!(AgentManifest, {
            "name": "complete-manifest",
            "description": "A complete test manifest",
            "template": {"name": "assistant", "kind": "Prompt", "description": "A helpful assistant"},
            "resources": [{"name": "model1", "kind": "model", "id": "gpt-4"}],
        });
        assert_eq!(found.name, text("complete-manifest"));
        assert!(found.template.is_prompt());
        assert_eq!(found.template.name, text("assistant"));
        assert_eq!(found.resources, [resource("model1", model("gpt-4"))]);
    }

    #[test]
    fn test_agent_manifest_with_dict_resources() {
        let found = read!(AgentManifest, {
            "name": "manifest-with-dict-resources",
            "description": "Test manifest with dict resources",
            "resources": {
                "gptModelDeployment": {"kind": "model", "id": "gpt-4o"},
                "webSearchInstance": {"kind": "tool", "id": "web-search"},
                "analyticsTool": {"kind": "tool", "id": "analytics"},
            },
        });
        assert_eq!(found.resources.len(), 3);
        for expected in [
            resource("gptModelDeployment", model("gpt-4o")),
            resource("webSearchInstance", tool("web-search")),
            resource("analyticsTool", tool("analytics")),
        ] {
            assert!(found.resources.contains(&expected), "{expected:?}");
        }
    }
}
