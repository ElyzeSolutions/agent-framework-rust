//! What a model fills in.

use agent_framework_core::Tool;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::{Condition, ProviderValue, Test};
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{Filter, Operator, Param, ParamType};
use serde_json::{Value, json};

use crate::support::{FakeStore, assert_error, call_error, object};

/// A tool with this filter, over a store that writes down what it gets.
pub(super) struct Bench {
    pub(super) store: FakeStore,
    pub(super) tool: Tool,
}

impl Bench {
    pub(super) fn new(filter: Filter) -> Self {
        let store = FakeStore::new();
        let tool = SearchTool::new(store.records())
            .filter(filter)
            .build()
            .unwrap();
        Self { store, tool }
    }

    pub(super) fn of(operator: impl Into<Operator>, param: Param) -> Self {
        Self::new(Filter::new("text", operator, param))
    }

    /// The filter that the store gets for these arguments.
    pub(super) async fn filter(&self, arguments: Value) -> Option<Condition> {
        let mut arguments = object(arguments);
        arguments.insert("query".to_owned(), json!("query"));
        self.tool.invoke(arguments, <_>::default()).await.unwrap();
        self.store.last_search().filter
    }

    pub(super) async fn refuses(&self, arguments: Value, path: &str, message: &str) {
        let mut arguments = object(arguments);
        arguments.insert("query".to_owned(), json!("query"));
        let (found, text) = call_error(&self.tool, Value::Object(arguments)).await;
        assert_eq!(found, path, "{text}");
        assert!(text.contains(message), "'{text}' must contain '{message}'");
    }

    pub(super) fn schema(&self, name: &str) -> Value {
        self.tool.spec().parameters["properties"][name].clone()
    }
}

/// The tests of a condition, in order.
pub(super) fn tests(condition: Option<Condition>) -> Vec<Test> {
    match condition {
        None => Vec::new(),
        Some(Condition::Field(condition)) => vec![condition.test],
        Some(Condition::And(parts) | Condition::Or(parts)) => parts
            .into_iter()
            .flat_map(|part| tests(Some(part)))
            .collect(),
        Some(Condition::Not(part)) => tests(Some(*part)),
    }
}

pub(super) fn provider(operator: &str, value: Value) -> Test {
    Test::Provider {
        operator: operator.to_owned(),
        value: ProviderValue::Json(value),
    }
}

fn numbers() -> ParamType {
    ParamType::list_of(ParamType::Integer)
}

#[tokio::test]
async fn test_param_without_default_preserves_unset_sentinel() {
    for required in [false, true] {
        let mut param = Param::new("tenant", ParamType::Text);
        if required {
            param = param.required();
        }
        let bench = Bench::of("eq", param);
        assert_eq!(bench.schema("tenant"), json!({"type": "string"}));
        let expected = if required {
            json!(["query", "tenant"])
        } else {
            json!(["query"])
        };
        assert_eq!(bench.tool.spec().parameters["required"], expected);
        let filter = bench.filter(json!({"tenant": "acme"})).await;
        assert_eq!(tests(filter), [Test::Eq("acme".into())]);
        if required {
            bench.refuses(json!({}), "tenant", "Missing required").await;
        } else {
            assert_eq!(bench.filter(json!({})).await, None);
        }
    }
}

#[test]
fn test_param_generates_native_schema_and_validates_constraints() {
    let category = Param::new("category", ParamType::one_of(["travel", "work"]));
    let bench = Bench::of("eq", category.description("The category.").required());
    let expected = json!({
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "The query to search for."},
            "category": {
                "enum": ["travel", "work"],
                "type": "string",
                "description": "The category.",
            },
        },
        "required": ["query", "category"],
        "additionalProperties": false,
    });
    assert_eq!(*bench.tool.spec().parameters, expected);

    let text = || ParamType::Text;
    let wrong = ErrorKind::InvalidValue;
    let range = Param::new("range", ParamType::Number).minimum(2).maximum(1);
    assert_error(range.check(), wrong, "minimum cannot exceed");
    let nested = Param::new("nested", ParamType::one_of([json!(["value"])]));
    assert_error(nested.check(), ErrorKind::InvalidType, "fixed values");
    let mixed = ParamType::AnyOf(vec![ParamType::Integer, text()]);
    for ty in [text(), mixed] {
        let param = Param::new("text", ty).minimum(1);
        assert_error(param.check(), wrong, "numeric constraints require numeric");
    }

    let code = Param::new("code", text().or_null()).max_length(8);
    let variants = code.schema().unwrap()["anyOf"].clone();
    assert_eq!(variants[0], json!({"type": "string", "maxLength": 8}));
    let schema = Bench::of("provider.numbers", Param::new("numbers", numbers())).schema("numbers");
    assert_eq!(
        schema,
        json!({"type": "array", "items": {"type": "integer"}})
    );
    let score = Param::new("score", ParamType::Number.or_null())
        .minimum(0)
        .maximum(1);
    let expected =
        json!({"anyOf": [{"type": "number"}, {"type": "null"}], "minimum": 0, "maximum": 1});
    assert_eq!(Bench::of("provider.score", score).schema("score"), expected);
    let level = Param::new("level", ParamType::one_of([json!(1), json!(null)]));
    level.minimum(1).check().unwrap();
}

#[tokio::test]
async fn test_param_native_schema_and_runtime_validation_for_container_types() {
    let items = Param::new("items", ParamType::list_of(ParamType::Text));
    let flags = Param::new("flags", ParamType::map_of(ParamType::Integer));
    let enabled = Param::new("enabled", ParamType::Bool).required();
    let bench = Bench::new(Filter::all([
        Filter::new("text", "provider.items", items.min_length(1).max_length(3)),
        Filter::new("text", "provider.flags", flags.max_length(2)),
        Filter::new("text", "provider.enabled", enabled),
    ]));
    let expected =
        json!({"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 3});
    assert_eq!(bench.schema("items"), expected);
    let expected =
        json!({"type": "object", "additionalProperties": {"type": "integer"}, "maxProperties": 2});
    assert_eq!(bench.schema("flags"), expected);
    assert_eq!(
        bench.tool.spec().parameters["required"],
        json!(["query", "enabled"])
    );

    let arguments = json!({"items": ["a"], "flags": {"one": 1}, "enabled": true});
    assert_eq!(tests(bench.filter(arguments).await).len(), 3);
    bench
        .refuses(
            json!({"items": [1], "enabled": true}),
            "items",
            "does not match",
        )
        .await;
    let long = json!({"items": ["a", "b", "c", "d"], "enabled": true});
    bench.refuses(long, "items", "longer than 3").await;
    bench
        .refuses(json!({}), "enabled", "Missing required")
        .await;
}

#[test]
fn test_param_default_is_bounded_before_copying() {
    let param = Param::new("values", numbers()).default_value(vec![0; 300]);
    assert_error(
        param.check(),
        ErrorKind::InvalidValue,
        "more than 256 nodes",
    );
}

#[tokio::test]
async fn test_search_tool_param_edge_paths() {
    let category = Param::new("category", ParamType::Text);
    let bench = Bench::new(Filter::ne("id", "ignored").and(Filter::eq("text", category)));
    let fixed = || Test::Ne("ignored".into());
    let filter = bench.filter(json!({"category": "travel"})).await;
    assert_eq!(tests(filter), [fixed(), Test::Eq("travel".into())]);
    assert_eq!(tests(bench.filter(json!({})).await), [fixed()]);

    let bad_name = Param::new("bad-name", ParamType::Text).check();
    assert_error(bad_name, ErrorKind::InvalidValue, "Invalid parameter name");
    let (path, text) = call_error(&bench.tool, json!({"query": 1})).await;
    assert!(
        path == "query" && text.contains("must be of type string"),
        "{text}"
    );
    bench
        .refuses(json!({"undeclared": "value"}), "*", "Unexpected argument")
        .await;
    let level = Param::new("level", ParamType::one_of([1, 2])).required();
    let level = Bench::of("eq", level);
    level
        .refuses(json!({"level": true}), "level", "must be one of")
        .await;

    let nullable = Param::new("nullable", ParamType::Text.or_null());
    let filter = Bench::of("provider.nullable", nullable)
        .filter(json!({"nullable": null}))
        .await;
    assert_eq!(tests(filter), [provider("provider.nullable", json!(null))]);

    let values = Param::new("values", ParamType::list_of(numbers()));
    let many = json!({"values": vec![vec![0; 20]; 20]});
    Bench::of("provider.values", values)
        .refuses(many, "values", "more than 256 nodes")
        .await;

    // JSON has no such number, so only the program can write one.
    let not_a_number = Filter::new("text", "provider.number", f64::NAN);
    let collection = FakeStore::new().records();
    let refused = SearchTool::new(collection).filter(not_a_number).build();
    assert_error(refused, ErrorKind::InvalidValue, "must be finite");
}
