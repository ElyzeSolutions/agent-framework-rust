//! A parameter that takes its condition away when the model gives null.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::{Condition, Test};
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{Filter, FilterValue, Param, ParamType};
use serde_json::{Value, json};

use super::params::{Bench, provider, tests};
use crate::support::{FakeStore, assert_error};

fn omitted(name: &str, ty: ParamType) -> Param {
    Param::new(name, ty.or_null())
        .default_value(Value::Null)
        .omit_if_null()
}

fn text() -> Param {
    omitted("text", ParamType::Text)
}

fn hotel() -> Test {
    Test::ContainsText("hotel".to_owned())
}

#[test]
fn test_param_omit_if_none_requires_nullable_type() {
    let list = ParamType::list_of(ParamType::Text.or_null());
    for ty in [ParamType::Text, ParamType::Integer, list] {
        let param = Param::new("value", ty)
            .default_value(Value::Null)
            .omit_if_null();
        assert_error(
            param.check(),
            ErrorKind::InvalidValue,
            "value type that accepts null",
        );
    }
}

#[test]
fn test_param_omit_if_none_requires_explicit_null_default() {
    let param = || Param::new("text", ParamType::Text.or_null()).omit_if_null();
    let wrong = ErrorKind::InvalidValue;
    assert_error(param().check(), wrong, "explicit default of null");
    assert_error(
        param().default_value("hotel").check(),
        wrong,
        "explicit default of null",
    );
    let required = param().default_value(Value::Null).required();
    assert_error(
        required.check(),
        wrong,
        "required parameter cannot declare a default",
    );
}

#[tokio::test]
async fn test_param_omit_if_none_exposes_nullable_schema_and_validates_values() {
    let bench = Bench::of("contains_text", text().max_length(8));
    let expected =
        json!({"anyOf": [{"type": "string", "maxLength": 8}, {"type": "null"}], "default": null});
    assert_eq!(bench.schema("text"), expected);
    assert_eq!(bench.tool.spec().parameters["required"], json!(["query"]));
    bench
        .refuses(json!({"text": 123}), "text", "does not match")
        .await;
    bench
        .refuses(json!({"text": "too long a value"}), "text", "longer than 8")
        .await;
}

#[tokio::test]
async fn test_search_tool_omits_only_null_param_values() {
    let fixed = ParamType::one_of([json!("hotel"), json!(null)]);
    let cases = [
        ("contains_text", ParamType::Text, json!("hotel"), hotel()),
        (
            "contains_text",
            ParamType::Text,
            json!(""),
            Test::ContainsText(String::new()),
        ),
        (
            "contains_text",
            ParamType::Text,
            json!("*"),
            Test::ContainsText("*".to_owned()),
        ),
        ("eq", fixed, json!("hotel"), Test::Eq("hotel".into())),
        (
            "in",
            ParamType::list_of(ParamType::Text),
            json!([]),
            Test::In(Vec::new()),
        ),
        (
            "provider.enabled",
            ParamType::Bool,
            json!(false),
            provider("provider.enabled", json!(false)),
        ),
    ];
    for (operator, ty, supplied, expected) in cases {
        let bench = Bench::of(operator, omitted("value", ty));
        assert_eq!(bench.filter(json!({})).await, None);
        assert_eq!(bench.filter(json!({"value": null})).await, None);
        let filter = bench.filter(json!({"value": supplied})).await;
        assert_eq!(tests(filter), [expected]);
        assert_eq!(bench.filter(json!({"value": null})).await, None);
    }
}

#[tokio::test]
async fn test_search_tool_null_omission_keeps_remaining_group_children() {
    let (fixed, open) = (
        Filter::eq("id", "one"),
        Filter::contains_text("text", text()),
    );
    let one = || Test::Eq("one".into());
    for is_and in [true, false] {
        let parts = [fixed.clone(), open.clone()];
        let bench = Bench::new(if is_and {
            Filter::all(parts)
        } else {
            Filter::any(parts)
        });
        for arguments in [json!({}), json!({"text": null})] {
            assert_eq!(tests(bench.filter(arguments).await), [one()]);
        }
        let filter = bench.filter(json!({"text": "hotel"})).await;
        assert_eq!(matches!(filter, Some(Condition::And(_))), is_and);
        assert_eq!(tests(filter), [one(), hotel()]);
    }
}

#[tokio::test]
async fn test_search_tool_null_omission_prunes_empty_groups() {
    let open = || Filter::contains_text("text", text());
    let one = || Test::Eq("one".into());
    for group in [Filter::all([open()]), Filter::any([open()]), !open()] {
        let alone = Bench::new(group.clone());
        let nested = Bench::new(Filter::all([Filter::eq("id", "one"), group]));
        for arguments in [json!({}), json!({"text": null})] {
            assert_eq!(alone.filter(arguments.clone()).await, None);
            assert_eq!(tests(nested.filter(arguments).await), [one()]);
        }
        let arguments = json!({"text": "hotel"});
        assert_eq!(tests(alone.filter(arguments.clone()).await), [hotel()]);
        assert_eq!(tests(nested.filter(arguments).await), [one(), hotel()]);
    }
}

#[tokio::test]
async fn test_search_tool_null_omission_is_opt_in_per_parameter() {
    let retained = Param::new("native", ParamType::Text.or_null()).default_value(Value::Null);
    let bench = Bench::new(Filter::all([
        Filter::contains_text("text", text()),
        Filter::new("text", "provider.nullable", retained.clone()),
    ]));
    for arguments in [json!({"text": null, "native": null}), json!({})] {
        let expected = [provider("provider.nullable", json!(null))];
        assert_eq!(tests(bench.filter(arguments).await), expected);
    }
    let strict = Bench::of("contains_text", retained);
    for arguments in [json!({"native": null}), json!({})] {
        strict.refuses(arguments, "", "requires a value").await;
    }
    let collection = FakeStore::new().records();
    let empty = Filter::contains_text("text", FilterValue::None);
    let built = SearchTool::new(collection).filter(empty).build();
    assert_error(built, ErrorKind::InvalidValue, "requires a value");
}

#[test]
fn test_search_tool_rejects_conflicting_null_omission_policies() {
    let kept = Param::new("text", ParamType::Text.or_null()).default_value(Value::Null);
    let filter =
        Filter::contains_text("text", text()).and(Filter::new("text", "provider.nullable", kept));
    let built = SearchTool::new(FakeStore::new().records())
        .filter(filter)
        .build();
    assert_error(built, ErrorKind::InvalidValue, "conflicting declarations");
}

#[test]
fn test_search_tool_rejects_null_omission_for_paging() {
    let param = |name: &str| omitted(name, ParamType::Integer).minimum(1).maximum(10);
    let tool = || SearchTool::new(FakeStore::new().records());
    let wrong = ErrorKind::InvalidValue;
    let built = tool().top(param("top")).build();
    assert_error(built, wrong, "top Param does not support omit_if_null");
    let built = tool().skip(param("skip")).build();
    assert_error(built, wrong, "skip Param does not support omit_if_null");
}
