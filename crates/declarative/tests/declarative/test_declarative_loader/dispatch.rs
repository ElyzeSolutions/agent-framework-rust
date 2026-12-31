//! Which part a definition is.

use std::fs;
use std::path::Path;

use agent_framework_declarative::{AllowedValues, Definition, from_yaml};

fn read(yaml: &str) -> Option<Definition> {
    let value = from_yaml(yaml).unwrap();
    Definition::from_value(&value, &AllowedValues::none()).unwrap()
}

/// The variant and the main fields, to compare all parts in one table.
fn describe(definition: Definition) -> (&'static str, String, Vec<Option<String>>) {
    match definition {
        Definition::Manifest(one) => ("manifest", String::new(), vec![one.name, one.description]),
        Definition::Agent(one) => ("agent", one.kind.unwrap(), vec![one.name, one.description]),
        Definition::Resource(one) => {
            use agent_framework_declarative::ResourceKind::{Model, Tool};
            let kind = one.kind.name().to_owned();
            let id = match one.kind {
                Model { id } | Tool { id, .. } => id,
                _ => None,
            };
            ("resource", kind, vec![one.name, id])
        }
        Definition::Tool(one) => {
            use agent_framework_declarative::ToolKind::{Mcp, OpenApi};
            let kind = one.kind.name().to_owned();
            let detail = match one.kind {
                Mcp(server) => server.server_name,
                OpenApi { specification, .. } => specification,
                _ => one.description,
            };
            ("tool", kind, vec![one.name, detail])
        }
        Definition::Connection(one) => {
            use agent_framework_declarative::ConnectionKind::{ApiKey, Reference};
            let kind = one.kind.name().to_owned();
            let fields = match one.kind {
                Reference { name, target } => vec![name, target],
                ApiKey { endpoint, key } => {
                    vec![key.map(|key| key.expose().to_owned()), endpoint]
                }
                other => vec![other.endpoint().map(str::to_owned), one.authentication_mode],
            };
            ("connection", kind, fields)
        }
        Definition::Property(one) => (
            "property",
            one.kind.unwrap(),
            vec![one.name, one.description],
        ),
        Definition::Approval(one) => ("approval", one.name().to_owned(), vec![]),
        other => panic!("{other:?}"),
    }
}

/// The text, the kind that comes out, and the texts in it.
type Case = (
    &'static str,
    (&'static str, &'static str),
    &'static [Option<&'static str>],
);

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One table with one line for each case."
)]
fn test_agent_schema_dispatch_all_types() {
    const URL: &str = "https://api.example.com";
    const SPEC: &str = "https://api.example.com/openapi.json";
    let table: &[Case] = &[
        (
            "name: my-manifest\ndescription: A test manifest",
            ("manifest", ""),
            &[Some("my-manifest"), Some("A test manifest")],
        ),
        (
            "kind: Prompt\nname: assistant\ndescription: A helpful assistant\nmodel:\n  id: gpt-4",
            ("agent", "Prompt"),
            &[Some("assistant"), Some("A helpful assistant")],
        ),
        (
            "kind: Agent\nname: base-agent\ndescription: A base agent",
            ("agent", "Agent"),
            &[Some("base-agent"), Some("A base agent")],
        ),
        (
            "kind: Model\nname: my-model\nid: gpt-4",
            ("resource", "model"),
            &[Some("my-model"), Some("gpt-4")],
        ),
        (
            "kind: Tool\nname: my-tool\nid: search-tool",
            ("resource", "tool"),
            &[Some("my-tool"), Some("search-tool")],
        ),
        (
            "kind: Resource\nname: generic-resource",
            ("resource", "Resource"),
            &[Some("generic-resource"), None],
        ),
        (
            "kind: function\nname: get_weather\ndescription: Get the weather",
            ("tool", "function"),
            &[Some("get_weather"), Some("Get the weather")],
        ),
        (
            "kind: custom\nname: custom_tool\ndescription: A custom tool",
            ("tool", "custom"),
            &[Some("custom_tool"), Some("A custom tool")],
        ),
        (
            "kind: web_search\nname: search\ndescription: Search the web",
            ("tool", "web_search"),
            &[Some("search"), Some("Search the web")],
        ),
        (
            "kind: file_search\nname: file_search\ndescription: Search files",
            ("tool", "file_search"),
            &[Some("file_search"), Some("Search files")],
        ),
        (
            "kind: mcp\nname: mcp_tool\ndescription: An MCP tool\nserverName: my-server",
            ("tool", "mcp"),
            &[Some("mcp_tool"), Some("my-server")],
        ),
        (
            "kind: openapi\nname: api_tool\ndescription: An OpenAPI tool\nspecification: https://api.example.com/openapi.json",
            ("tool", "openapi"),
            &[Some("api_tool"), Some(SPEC)],
        ),
        (
            "kind: code_interpreter\nname: code_tool\ndescription: A code interpreter tool",
            ("tool", "code_interpreter"),
            &[Some("code_tool"), Some("A code interpreter tool")],
        ),
        (
            "kind: reference\nname: my-connection\ntarget: target-connection",
            ("connection", "reference"),
            &[Some("my-connection"), Some("target-connection")],
        ),
        (
            "kind: remote\nendpoint: https://api.example.com",
            ("connection", "remote"),
            &[Some(URL), None],
        ),
        (
            "kind: key\napiKey: secret-key\nendpoint: https://api.example.com",
            ("connection", "key"),
            &[Some("secret-key"), Some(URL)],
        ),
        (
            "kind: anonymous\nendpoint: https://api.example.com",
            ("connection", "anonymous"),
            &[Some(URL), None],
        ),
        (
            "kind: connection\nauthenticationMode: oauth",
            ("connection", "connection"),
            &[None, Some("oauth")],
        ),
        (
            "kind: array\nname: items\ndescription: An array of items",
            ("property", "array"),
            &[Some("items"), Some("An array of items")],
        ),
        (
            "kind: object\nname: config\ndescription: Configuration object",
            ("property", "object"),
            &[Some("config"), Some("Configuration object")],
        ),
        (
            "kind: property\nname: field\ndescription: A property field",
            ("property", "property"),
            &[Some("field"), Some("A property field")],
        ),
        ("kind: always", ("approval", "always"), &[]),
        ("kind: never", ("approval", "never"), &[]),
        (
            "kind: specify\nalwaysRequireApprovalTools: []\nneverRequireApprovalTools: []",
            ("approval", "specify"),
            &[],
        ),
        ("kind: approval_mode", ("approval", "approval_mode"), &[]),
    ];
    for (yaml, (part, kind), fields) in table {
        let found = describe(read(yaml).unwrap());
        let fields: Vec<_> = fields
            .iter()
            .map(|field| field.map(str::to_owned))
            .collect();
        assert_eq!(found, (*part, (*kind).to_owned(), fields), "{yaml}");
    }
}

#[test]
fn test_agent_schema_dispatch_unknown_kind() {
    assert_eq!(read("kind: unknown_type\nname: test"), None);
}

fn agent(yaml: &str) -> agent_framework_declarative::AgentDefinition {
    match read(yaml) {
        Some(Definition::Agent(agent)) => *agent,
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_agent_schema_dispatch_complex_agent_manifest() {
    let yaml = "
name: complex-manifest
description: A complete manifest
template:
  kind: Prompt
  name: assistant
  description: A helpful assistant
  model:
    id: gpt-4
    provider: openai
  tools:
    - kind: web_search
      name: search
      description: Search the web
    - kind: function
      name: calculator
      description: Calculate math
resources:
  - kind: model
    name: model1
    id: gpt-4
  - kind: tool
    name: tool1
    id: search
";
    let Some(Definition::Manifest(manifest)) = read(yaml) else {
        panic!("no manifest")
    };
    assert_eq!(manifest.name.as_deref(), Some("complex-manifest"));
    assert_eq!(manifest.description.as_deref(), Some("A complete manifest"));
    assert!(manifest.template.is_prompt());
    assert_eq!(manifest.template.name.as_deref(), Some("assistant"));
    assert_eq!(manifest.template.tools.len(), 2);
    let kinds: Vec<_> = manifest
        .resources
        .iter()
        .map(|one| one.kind.name())
        .collect();
    assert_eq!(kinds, ["model", "tool"]);
}

#[test]
fn test_agent_schema_dispatch_prompt_agent_with_tools() {
    let agent = agent(
        "
kind: Prompt
name: multi-tool-agent
description: Agent with multiple tools
model:
  id: gpt-4
tools:
  - kind: web_search
    name: search
    description: Search the web
  - kind: function
    name: get_weather
    description: Get weather information
  - kind: code_interpreter
    name: code
    description: Execute code
",
    );
    assert_eq!(agent.name.as_deref(), Some("multi-tool-agent"));
    let kinds: Vec<_> = agent.tools.iter().map(|tool| tool.kind.name()).collect();
    assert_eq!(kinds, ["web_search", "function", "code_interpreter"]);
}

#[test]
fn test_agent_schema_dispatch_model_resource() {
    let found = describe(read("kind: Model\nname: my-model\nid: gpt-4").unwrap());
    assert_eq!((found.0, found.1.as_str()), ("resource", "model"));
    assert_eq!(found.2[1].as_deref(), Some("gpt-4"));
}

#[test]
fn test_agent_schema_dispatch_property_schema_with_nested_properties() {
    let yaml = "
kind: property_schema
strict: true
properties:
  - kind: property
    name: name
    description: User name
  - kind: object
    name: address
    description: User address
    properties:
      - kind: property
        name: street
        description: Street address
      - kind: property
        name: city
        description: City name
  - kind: array
    name: tags
    description: User tags
";
    let Some(Definition::Schema(schema)) = read(yaml) else {
        panic!("no schema")
    };
    assert!(schema.strict);
    let kinds: Vec<_> = schema
        .properties
        .iter()
        .filter_map(|one| one.kind.as_deref())
        .collect();
    assert_eq!(kinds, ["property", "object", "array"]);
    assert_eq!(schema.properties[1].properties.len(), 2);
}

#[test]
fn test_agent_schema_dispatch_agent_samples() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples/agents");
    let mut count = 0;
    for folder in fs::read_dir(samples).unwrap() {
        for file in fs::read_dir(folder.unwrap().path()).unwrap() {
            let path = file.unwrap().path();
            let yaml = fs::read_to_string(&path).unwrap();
            assert!(agent(&yaml).is_prompt(), "{}", path.display());
            count += 1;
        }
    }
    assert_eq!(count, 13);
}
