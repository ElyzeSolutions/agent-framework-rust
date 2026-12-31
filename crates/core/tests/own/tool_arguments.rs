//! Arguments of tools: rules that no test of the Python version checks.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use agent_framework_core::types::{Arguments, JsonMap};
use agent_framework_core::{
    ArgumentError, Json, Tool, ToolContext, ToolError, Values, same_arguments,
};
use serde_json::{Value, json};

fn map(value: Value) -> JsonMap {
    let Value::Object(map) = value else {
        panic!("not an object: {value}")
    };
    map
}

fn check(tool: &Tool, arguments: Value) -> Result<Value, ArgumentError> {
    match tool.check_arguments(map(arguments)) {
        Ok(arguments) => Ok(Value::Object(arguments)),
        Err(ToolError::InvalidArguments(error)) => Err(error),
        Err(other) => panic!("{other:?}"),
    }
}

fn with_schema(schema: Value) -> Tool {
    Tool::with_schema("t", "", schema, async |arguments: JsonMap, _| {
        Json(arguments)
    })
}

#[test]
fn a_fixed_value_is_checked_before_the_type() {
    let schema = json!({"properties": {"size": {"enum": [1, 2], "type": "integer"}}});
    let error = check(&with_schema(schema), json!({"size": "big"})).unwrap_err();
    assert_eq!(
        error.detail,
        "Invalid value for 'size' in 't': value is not in [1, 2]"
    );
    assert_eq!(error.rule, "must be one of [1, 2]");
}

#[test]
fn a_schema_of_the_program_is_checked_at_its_top_only() {
    let tool = with_schema(json!({
        "type": "object",
        "properties": {
            "count": {"type": "integer"},
            "free": {},
            "odd": {"type": "no-such-type"},
            "deep": {"type": "object", "properties": {"n": {"type": "integer"}}, "required": ["n"]},
        },
    }));
    for (arguments, rule) in [
        (json!({"count": "3"}), "must be of type integer"),
        (json!({"count": true}), "must be of type integer"),
        (json!({"count": null}), "must be of type integer"),
        (json!({"deep": []}), "must be of type object"),
    ] {
        assert_eq!(check(&tool, arguments).unwrap_err().rule, rule);
    }
    let accepted = json!({"count": 3, "free": [1], "odd": 1, "deep": {"n": "text"}, "other": 1});
    assert_eq!(check(&tool, accepted.clone()).unwrap(), accepted);
}

/// Checked with Python 1.29.0.
#[test]
fn a_schema_of_the_program_is_checked_as_in_python() {
    for (schema, sent, expected) in [
        (json!({"const": 1}), json!(2), Ok(json!(2))),
        (json!({"enum": []}), json!(1), Ok(json!(1))),
        (json!({"enum": [1, 2]}), json!(1.0), Ok(json!(1.0))),
        (
            json!({"enum": [1, 2], "type": "integer"}),
            json!(1.0),
            Ok(json!(1)),
        ),
        (json!({"type": "integer"}), json!(-0.0), Ok(json!(0))),
        (json!({"type": []}), json!(1), Ok(json!(1))),
        (json!(true), json!(3.0), Ok(json!(3.0))),
        (
            json!({"type": "object", "properties": {"n": {"type": "integer"}}}),
            json!({"n": 3.0}),
            Ok(json!({"n": 3.0})),
        ),
        (
            json!({"type": ["integer"]}),
            json!("x"),
            Err("Invalid type for 'v' in 't': expected one of [integer], got string"),
        ),
        (
            json!({"type": ["integer", "null"]}),
            json!("x"),
            Err("Invalid type for 'v' in 't': expected one of [integer, null], got string"),
        ),
    ] {
        let tool = with_schema(json!({"type": "object", "properties": {"v": schema}}));
        let result = check(&tool, json!({"v": sent}));
        let result = result.map(|arguments| arguments["v"].clone());
        assert_eq!(
            result.map_err(|error| error.detail),
            expected.map_err(str::to_owned),
            "{schema}"
        );
    }
    let closed = with_schema(json!({"type": "object", "additionalProperties": false}));
    let error = check(&closed, json!({"b": 1, "a": 2})).unwrap_err();
    assert_eq!(error.detail, "Unexpected argument(s) for 't': a, b");
}

/// The check looks at the top only, and Python gives `3.0` to its function. A Rust type wants a real whole number.
#[test]
fn a_whole_number_deep_in_a_schema_of_the_program_fits_a_rust_type() {
    #[derive(serde::Deserialize)]
    struct Input {
        place: Place,
    }
    let schema = json!({
        "type": "object",
        "properties": {
            "place": {
                "type": "object",
                "properties": {"street": {"type": "string"}, "number": {"type": "integer"}},
            },
        },
    });
    let tool = Tool::with_schema("t", "", schema, async |input: Input, _| input.place.number);
    let send = |number: Value| check(&tool, json!({"place": {"street": "s", "number": number}}));
    assert_eq!(send(json!(7.0)).unwrap()["place"]["number"], json!(7));
    // Only a typed tool reads numbers from a text.
    assert!(send(json!("7")).is_err());
    assert!(send(json!(7.5)).is_err());
}

#[test]
fn names_come_in_alphabetical_order() {
    let schema = json!({"properties": {"b": {}, "a": {}}, "required": ["b", "a"], "additionalProperties": false});
    let tool = with_schema(schema);
    let error = check(&tool, json!({"z": 1})).unwrap_err();
    assert_eq!(error.detail, "Missing required argument(s) for 't': a, b");
    let error = check(&tool, json!({"a": 1, "b": 1, "z": 1, "secret": 1})).unwrap_err();
    assert_eq!(error.detail, "Unexpected argument(s) for 't': secret, z");
    // The text for the model must not repeat a name that the model made up.
    assert_eq!(error.to_string(), "Argument '*' is not a known name.");
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Place {
    street: String,
    number: u32,
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Way {
    Mail { place: Place, copies: i64 },
    Pickup { floor: i64 },
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Order {
    count: i64,
    #[serde(default)]
    price: Option<f64>,
    #[serde(default)]
    urgent: bool,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    sizes: Vec<u8>,
    #[serde(default)]
    stock: BTreeMap<String, i64>,
    #[serde(default)]
    pair: Option<(i64, String)>,
    #[serde(default)]
    place: Option<Place>,
    #[serde(default)]
    ways: Vec<Way>,
}

fn order() -> Tool {
    Tool::new("order", "", async |order: Order| Json(order))
}

#[test]
fn a_rust_type_gets_the_types_that_it_wants_at_each_depth() {
    for (sent, expected) in [
        (json!({"count": "3"}), json!({"count": 3})),
        (json!({"count": " 3 "}), json!({"count": 3})),
        (json!({"count": "3.0"}), json!({"count": 3})),
        (json!({"count": "-1"}), json!({"count": -1})),
        (json!({"count": 3.0}), json!({"count": 3})),
        (
            json!({"count": 1, "price": "1.5"}),
            json!({"count": 1, "price": 1.5}),
        ),
        (
            json!({"count": 1, "price": null}),
            json!({"count": 1, "price": null}),
        ),
        (
            json!({"count": 1, "urgent": "True"}),
            json!({"count": 1, "urgent": true}),
        ),
        (
            json!({"count": 1, "note": "3"}),
            json!({"count": 1, "note": "3"}),
        ),
        (
            json!({"count": 1, "sizes": ["1", 2.0]}),
            json!({"count": 1, "sizes": [1, 2]}),
        ),
        (
            json!({"count": 1, "stock": {"a": "5"}}),
            json!({"count": 1, "stock": {"a": 5}}),
        ),
        (
            json!({"count": 1, "pair": ["1", "2"]}),
            json!({"count": 1, "pair": [1, "2"]}),
        ),
        (
            json!({"count": 1, "place": {"street": "1", "number": "7"}}),
            json!({"count": 1, "place": {"street": "1", "number": 7}}),
        ),
        (
            json!({"count": 1, "ways": [
                {"kind": "pickup", "floor": "2"},
                {"kind": "mail", "copies": "2", "place": {"street": "s", "number": 7.0}},
            ]}),
            json!({"count": 1, "ways": [
                {"kind": "pickup", "floor": 2},
                {"kind": "mail", "copies": 2, "place": {"street": "s", "number": 7}},
            ]}),
        ),
    ] {
        assert_eq!(check(&order(), sent.clone()).unwrap(), expected, "{sent}");
    }
}

#[test]
fn a_wrong_value_for_a_rust_type_names_its_place_and_not_the_value() {
    for (sent, text) in [
        (json!({}), "Argument 'count' is required."),
        (
            json!({"count": "3.5"}),
            "Argument 'count' must be of type integer.",
        ),
        (
            json!({"count": 3.5}),
            "Argument 'count' must be of type integer.",
        ),
        (
            json!({"count": ""}),
            "Argument 'count' must be of type integer.",
        ),
        (
            json!({"count": 1, "price": "nan"}),
            "Argument 'price' must be of type number or null.",
        ),
        (
            json!({"count": 1, "note": 1}),
            "Argument 'note' must be of type string or null.",
        ),
        (
            json!({"count": 1, "sizes": "[1]"}),
            "Argument 'sizes' must be of type array.",
        ),
        (
            json!({"count": 1, "sizes": [1, "secret"]}),
            "Argument 'sizes[1]' must be of type integer.",
        ),
        (
            json!({"count": 1, "stock": {"secret": "x"}}),
            "Argument 'stock.*' must be of type integer.",
        ),
        (
            json!({"count": 1, "place": {"street": "x"}}),
            "Argument 'place.number' is required.",
        ),
        (
            json!({"count": 1, "sizes": [300]}),
            "Argument 'sizes[0]' must be at most 255.",
        ),
        (
            json!({"count": 1, "sizes": ["-1"]}),
            "Argument 'sizes[0]' must be at least 0.",
        ),
        (
            json!({"count": 1, "ways": [{"kind": "x"}]}),
            "Argument 'ways[0]' has none of the allowed forms.",
        ),
        (
            json!({"count": 1, "ways": [{"kind": "pickup", "floor": "secret"}]}),
            "Argument 'ways[0].floor' must be of type integer.",
        ),
    ] {
        let error = check(&order(), sent).unwrap_err();
        assert_eq!(error.to_string(), text);
        assert!(error.detail.starts_with("Invalid arguments for 'order': "));
    }
}

#[test]
fn a_name_that_a_rust_type_does_not_know_does_not_disturb() {
    assert!(check(&order(), json!({"count": 1, "other": 1})).is_ok());
}

#[test]
fn a_type_that_holds_itself_is_checked_without_an_end() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(untagged)]
    enum Tree {
        Leaf { value: i64 },
        Pair { left: Box<Tree>, right: Box<Tree> },
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        tree: Tree,
    }
    fn count(tree: &Tree) -> i64 {
        match tree {
            Tree::Leaf { value } => *value,
            Tree::Pair { left, right } => count(left) + count(right),
        }
    }
    let tool = Tool::new("sum", "", async |input: Input| count(&input.tree));
    let mut tree = json!({"value": "1"});
    for _ in 0..60 {
        tree = json!({"left": tree, "right": {"value": "1"}});
    }
    assert!(check(&tool, json!({"tree": tree})).is_ok());
    let mut tree = json!({"value": "x"});
    for _ in 0..60 {
        tree = json!({"left": tree, "right": {"value": "x"}});
    }
    assert!(check(&tool, json!({"tree": tree})).is_err());
}

#[tokio::test]
async fn wrong_arguments_cost_nothing_when_only_the_rust_type_refuses_them() {
    // The schema of the program allows any text, and the type of the function wants a number.
    #[derive(serde::Deserialize)]
    struct Input {
        n: i64,
    }
    let tool = Tool::with_schema("t", "", json!({}), async |input: Input, _| input.n);
    let result = tool.invoke(map(json!({"n": "x"})), ToolContext::default());
    assert!(matches!(result.await, Err(ToolError::InvalidArguments(_))));
    assert_eq!((tool.call_count(), tool.failure_count()), (0, 0));
}

#[tokio::test]
async fn text_that_is_not_json_arrives_as_raw() {
    let strict = with_schema(json!({"properties": {"q": {"type": "string"}}, "required": ["q"]}));
    let arguments = Arguments::from("nope").to_map();
    let error = check(&strict, Value::Object(arguments.clone())).unwrap_err();
    assert_eq!(error.to_string(), "Argument 'q' is required.");
    let open = with_schema(json!({"type": "object"}));
    let value = open.invoke_raw(arguments, ToolContext::default()).await;
    assert_eq!(value.unwrap(), json!({"raw": "nope"}));
}

#[tokio::test]
async fn the_model_cannot_fill_a_value_of_the_program() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {}
    let tool = Tool::with_context("who", "", async |_: Input, context: ToolContext| {
        context.values.json("user_id").cloned().unwrap_or_default()
    });
    let context = ToolContext {
        values: Values::new().with_json("user_id", "real"),
        ..ToolContext::default()
    };
    let arguments = map(json!({"user_id": "forged", "context": {"user_id": "forged"}}));
    let value = tool.invoke_raw(arguments, context).await.unwrap();
    assert_eq!(value, json!("real"));
}

#[tokio::test]
async fn a_direct_call_does_not_ask_for_an_approval() {
    let tool = with_schema(json!({})).needs_approval();
    let result = tool.invoke(JsonMap::new(), ToolContext::default()).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn a_call_that_is_refused_changes_no_counter() {
    let tool = with_schema(json!({})).max_calls(NonZeroU32::MIN);
    let call = || tool.invoke(JsonMap::new(), ToolContext::default());
    assert!(call().await.is_ok());
    let Err(ToolError::Refused(text)) = call().await else {
        panic!("the limit did not hold");
    };
    assert_eq!(
        text,
        "Function 't' has reached its maximum invocation limit, you can no longer use this tool."
    );
    assert_eq!((tool.call_count(), tool.failure_count()), (1, 0));
    tool.reset_counts();
    assert!(call().await.is_ok());
}

#[tokio::test]
async fn a_dropped_call_counts_as_a_call_and_not_as_a_failure() {
    let tool = Tool::with_schema("t", "", json!({}), async |_: JsonMap, _| {
        std::future::pending::<()>().await;
    });
    let call = tool.invoke(JsonMap::new(), ToolContext::default());
    let limit = std::time::Duration::from_millis(5);
    assert!(tokio::time::timeout(limit, call).await.is_err());
    assert_eq!((tool.call_count(), tool.failure_count()), (1, 0));
}

#[test]
fn an_approval_holds_for_exactly_the_same_arguments() {
    let same = |one: Value, other: Value| same_arguments(&map(one), &map(other));
    assert!(same(
        json!({"a": {"x": [1, null], "y": 1.5}, "b": "t"}),
        serde_json::from_str(r#"{"b": "t", "a": {"y": 1.5, "x": [1, null]}}"#).unwrap()
    ));
    for (one, other) in [
        (json!(1), json!(1.0)),
        (json!(1), json!(true)),
        (json!(1), json!("1")),
        (json!(0.0), json!(-0.0)),
        (json!([1, 2]), json!([2, 1])),
        (json!([1]), json!([1, 1])),
        (json!({"x": 1}), json!({"x": 1, "y": null})),
        (json!({"x": null}), json!({"y": null})),
    ] {
        assert!(
            !same(json!({"a": one}), json!({"a": other})),
            "{one} {other}"
        );
        assert!(same(json!({"a": one}), json!({"a": one})));
    }
}

/// serde knows more than the schema. What it takes and what fits one part of the schema must stay possible.
#[test]
fn a_limit_never_refuses_a_good_value() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(untagged)]
    enum Count {
        Small(u8),
        Large(u32),
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Order {
        #[serde(alias = "number")]
        id: u32,
        count: Count,
        #[schemars(length(max = 2))]
        words: Option<String>,
    }
    let tool = Tool::new("order", "", async |order: Order| {
        let count = match order.count {
            Count::Small(count) => count.into(),
            Count::Large(count) => count,
        };
        Json(json!([order.id, count, order.words]))
    });
    for good in [
        json!({"id": 1, "count": 300}),
        json!({"id": 1, "count": 3}),
        json!({"number": 1, "count": 3, "words": null}),
    ] {
        check(&tool, good).unwrap();
    }
    let error = check(&tool, json!({"id": 1, "count": 3, "words": "abc"})).unwrap_err();
    assert_eq!(error.path, "words");
    assert_eq!(error.rule, "must have at most 2 characters");
}
