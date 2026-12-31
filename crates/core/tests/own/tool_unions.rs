//! Arguments that can have more than one form. The expected values are the ones of Python 1.29.0, where nothing else is said.

use std::collections::BTreeMap;

use agent_framework_core::{ArgumentError, Tool, ToolError};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Input<T> {
    #[expect(dead_code, reason = "only the arguments count")]
    v: T,
}

/// Checks the argument `v` of a tool that wants a `T`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "the tests are easier to read with values"
)]
fn check<T: DeserializeOwned + schemars::JsonSchema + Send + 'static>(
    sent: Value,
) -> Result<Value, ArgumentError> {
    let tool = Tool::new("t", "", async |_: Input<T>| "ok");
    let Value::Object(arguments) = json!({"v": sent}) else {
        panic!("not an object")
    };
    match tool.check_arguments(arguments) {
        Ok(arguments) => Ok(arguments["v"].clone()),
        Err(ToolError::InvalidArguments(error)) => Err(error),
        Err(other) => panic!("{other:?}"),
    }
}

/// `$name` is one of the types, tried in this order.
macro_rules! either {
    ($name:ident, $first:ty, $second:ty) => {
        #[derive(serde::Deserialize, schemars::JsonSchema)]
        #[serde(untagged)]
        #[expect(dead_code, reason = "only the arguments count")]
        enum $name {
            First($first),
            Second($second),
        }
    };
}

/// A postal code such as `01234` must not become a number when a list of texts is allowed.
#[test]
fn a_text_stays_a_text_when_a_text_is_allowed() {
    either!(Lists, Vec<i64>, Vec<String>);
    either!(Maps, BTreeMap<String, i64>, BTreeMap<String, String>);
    for sent in [json!(["01234"]), json!(["1", "x"]), json!([1, 2])] {
        assert_eq!(check::<Lists>(sent.clone()).unwrap(), sent);
    }
    assert_eq!(
        check::<Maps>(json!({"a": "01"})).unwrap(),
        json!({"a": "01"})
    );
    // No list has both, so the numbers win: a number never becomes a text.
    assert_eq!(check::<Lists>(json!(["1", 2])).unwrap(), json!([1, 2]));
    either!(Turned, Vec<String>, Vec<i64>);
    assert_eq!(check::<Turned>(json!(["1", 2])).unwrap(), json!([1, 2]));
    assert_eq!(check::<Option<Turned>>(json!(["1"])).unwrap(), json!(["1"]));
}

#[test]
fn a_union_in_a_union_gets_its_types() {
    either!(Many, i64, Vec<i64>);
    assert_eq!(check::<Option<Many>>(json!("3")).unwrap(), json!(3));
    assert_eq!(check::<Option<Many>>(json!(["3"])).unwrap(), json!([3]));
    assert_eq!(check::<Option<Many>>(Value::Null).unwrap(), Value::Null);
    either!(Text, i64, String);
    assert_eq!(check::<Option<Text>>(json!("3")).unwrap(), json!("3"));
}

/// The schema of such a map has a pattern for the names.
#[test]
fn a_map_with_numbers_as_keys_converts_its_values() {
    type Signed = BTreeMap<i64, i64>;
    type Unsigned = BTreeMap<u8, i64>;
    let expected = json!({"1": 5});
    assert_eq!(check::<Signed>(json!({"1": "5"})).unwrap(), expected);
    assert_eq!(check::<Unsigned>(json!({"1": "5"})).unwrap(), expected);
    assert_eq!(
        check::<Option<Signed>>(json!({"1": "5"})).unwrap(),
        expected
    );
    assert_eq!(
        check::<Signed>(json!({"-1": 5.0})).unwrap(),
        json!({"-1": 5})
    );
    let error = check::<Signed>(json!({"1": "secret"})).unwrap_err();
    assert_eq!(error.to_string(), "Argument 'v.*' must be of type integer.");
    let error = check::<Signed>(json!({"secret": 1})).unwrap_err();
    assert_eq!(error.to_string(), "Argument 'v.*' is not a known name.");
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[expect(dead_code, reason = "only the arguments count")]
struct Number {
    value: i64,
    n: i64,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(dead_code, reason = "only the arguments count")]
struct Text {
    value: String,
    n: i64,
}

/// The schema of a variant with a type of its own has the name of the variant beside a `$ref`.
#[test]
fn the_name_of_a_variant_chooses_the_type() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(tag = "kind", rename_all = "lowercase")]
    #[expect(dead_code, reason = "only the arguments count")]
    enum Part {
        Number(Number),
        Text(Text),
    }
    assert_eq!(
        check::<Part>(json!({"kind": "text", "value": "01", "n": "2"})).unwrap(),
        json!({"kind": "text", "value": "01", "n": 2})
    );
    assert_eq!(
        check::<Vec<Part>>(json!([{"kind": "number", "value": "01", "n": "2"}])).unwrap(),
        json!([{"kind": "number", "value": 1, "n": 2}])
    );
    let error = check::<Part>(json!({"kind": "text", "value": 1, "n": 2})).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Argument 'v.value' must be of type string."
    );
    let error = check::<Part>(json!({"kind": "text", "n": 2})).unwrap_err();
    assert!(!error.to_string().contains("text"), "{error}");
}

#[test]
fn a_flat_enum_beside_other_fields_gets_its_types() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(tag = "kind", rename_all = "lowercase")]
    #[expect(dead_code, reason = "only the arguments count")]
    enum Part {
        Number(Number),
        Text(Text),
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[expect(dead_code, reason = "only the arguments count")]
    struct Flat {
        count: String,
        #[serde(flatten)]
        extra: BTreeMap<String, Value>,
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[expect(dead_code, reason = "only the arguments count")]
    struct Outer {
        size: Option<i64>,
        #[serde(flatten)]
        part: Part,
    }
    assert_eq!(
        check::<Outer>(json!({"size": "1", "kind": "number", "value": "01", "n": 2.0})).unwrap(),
        json!({"size": 1, "kind": "number", "value": 1, "n": 2})
    );
    let free = json!({"count": "3", "other": "4"});
    assert_eq!(check::<Flat>(free.clone()).unwrap(), free);
}

#[test]
fn a_number_keeps_all_its_digits() {
    assert_eq!(
        check::<u64>(json!("18446744073709551615")).unwrap(),
        json!(u64::MAX)
    );
    assert_eq!(check::<i64>(json!(1e18)).unwrap(), json!(10_i64.pow(18)));
    assert_eq!(check::<i64>(json!("+3")).unwrap(), json!(3));
    // JSON has no number for these texts. Python knows infinity, serde_json does not.
    for sent in ["1e400", "inf", "NaN", "0x10", "", "3 4"] {
        assert!(check::<f64>(json!(sent)).is_err(), "{sent}");
    }
    for sent in [json!(1e300), json!("3."), json!("9223372036854775808")] {
        assert!(check::<i64>(sent.clone()).is_err(), "{sent}");
    }
}

/// A second check of checked arguments changes nothing: the engine checks again after a middleware.
#[test]
fn a_second_check_changes_nothing() {
    either!(Lists, Vec<i64>, Vec<String>);
    for sent in [json!(["1", 2]), json!(["01"]), json!([3.0])] {
        let once = check::<Lists>(sent).unwrap();
        assert_eq!(check::<Lists>(once.clone()).unwrap(), once);
    }
}

/// Each step must take the same time, however deep the value is.
#[test]
fn a_long_list_of_variants_takes_linear_time() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(tag = "kind", rename_all = "lowercase")]
    #[expect(dead_code, reason = "only the arguments count")]
    enum Tree {
        Leaf { value: i64 },
        Pair { left: Box<Tree>, right: Box<Tree> },
    }
    let mut tree = json!({"kind": "leaf", "value": "1"});
    for _ in 0..60 {
        tree = json!({"kind": "pair", "left": tree, "right": {"kind": "leaf", "value": "2"}});
    }
    let trees = Value::Array(vec![tree; 200]);
    let start = std::time::Instant::now();
    let checked = check::<Vec<Tree>>(trees).unwrap();
    assert_eq!(checked[199]["right"]["value"], json!(2));
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}
