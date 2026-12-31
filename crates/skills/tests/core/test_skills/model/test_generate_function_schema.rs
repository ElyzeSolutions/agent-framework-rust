use std::collections::HashMap;

use agent_framework_skills::{InlineSkillScript, SkillScript};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::super::support::says;

#[derive(Deserialize, JsonSchema)]
struct Query {
    #[expect(dead_code, reason = "only its schema counts")]
    query: String,
}

/// A script that takes these arguments and does nothing.
fn takes<A: DeserializeOwned + JsonSchema + Send + 'static>(name: &str) -> InlineSkillScript {
    InlineSkillScript::new(name, async |_: A| "").unwrap()
}

fn properties(script: &InlineSkillScript) -> Vec<&String> {
    let schema = script.parameters_schema().unwrap();
    schema["properties"].as_object().unwrap().keys().collect()
}

fn required(script: &InlineSkillScript) -> &Value {
    &script.parameters_schema().unwrap()["required"]
}

#[test]
fn test_simple_function() {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Search {
        query: String,
        limit: i64,
    }
    let script = takes::<Search>("analyze");
    assert_eq!(script.parameters_schema().unwrap()["type"], "object");
    assert_eq!(properties(&script), ["limit", "query"]);
    let mut names: Vec<_> = required(&script).as_array().unwrap().iter().collect();
    names.sort_by_key(|name| name.as_str());
    assert_eq!(names, ["limit", "query"]);
}

#[test]
fn test_optional_parameter() {
    fn half_a_minute() -> i64 {
        30
    }
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Fetch {
        url: String,
        #[serde(default = "half_a_minute")]
        timeout: i64,
    }
    let script = takes::<Fetch>("fetch");
    assert_eq!(properties(&script), ["timeout", "url"]);
    assert_eq!(*required(&script), json!(["url"]));
}

#[test]
fn test_no_parameters_returns_none() {
    assert_eq!(says("noop", "").parameters_schema(), None);
}

/// The map takes the names that the type does not know. It is no argument itself.
#[test]
fn test_skips_var_keyword() {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Open {
        name: String,
        #[serde(flatten)]
        kwargs: HashMap<String, Value>,
    }
    assert_eq!(properties(&takes::<Open>("func")), ["name"]);
}

#[test]
fn test_async_function() {
    #[derive(Deserialize, JsonSchema)]
    struct Address {
        url: String,
    }
    let script = InlineSkillScript::new("fetch_data", async |address: Address| {
        tokio::task::yield_now().await;
        address.url
    });
    assert_eq!(properties(&script.unwrap()), ["url"]);
}

#[test]
fn test_bool_and_float_types() {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Settings {
        verbose: bool,
        threshold: f64,
    }
    let script = takes::<Settings>("process");
    let properties = &script.parameters_schema().unwrap()["properties"];
    assert_eq!(properties["verbose"]["type"], "boolean");
    assert_eq!(properties["threshold"]["type"], "number");
}

/// The schema is made one time, when the script is made.
#[test]
fn test_lazy_generation_is_cached() {
    let script = takes::<Query>("analyze");
    let first = script.parameters_schema().unwrap();
    let second = script.parameters_schema().unwrap();
    assert!(std::ptr::eq(first, second));
}

mod of_a_script {
    mod test_skill_script_parameters_schema {
        use super::super::*;

        #[test]
        fn test_auto_generated_from_function() {
            assert_eq!(properties(&takes::<Query>("analyze")), ["query"]);
        }

        #[test]
        fn test_no_params_function_returns_none() {
            assert_eq!(says("noop", "").parameters_schema(), None);
        }

        #[test]
        fn test_kwargs_only_function_returns_none() {
            let script = takes::<HashMap<String, Value>>("func");
            assert_eq!(script.parameters_schema(), None);
        }

        /// Python looks at the function on the first question. Here a second question can look at nothing: the schema is a value.
        #[test]
        fn test_no_params_caching_does_not_reinspect() {
            use std::sync::atomic::{AtomicUsize, Ordering};

            static ASKED: AtomicUsize = AtomicUsize::new(0);
            #[derive(Deserialize)]
            struct Nothing {}
            impl JsonSchema for Nothing {
                fn schema_name() -> std::borrow::Cow<'static, str> {
                    "Nothing".into()
                }
                fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                    ASKED.fetch_add(1, Ordering::Relaxed);
                    schemars::json_schema!({"type": "object"})
                }
            }
            let script = takes::<Nothing>("noop");
            let asked = ASKED.load(Ordering::Relaxed);
            assert_eq!(script.parameters_schema(), None);
            assert_eq!(script.parameters_schema(), None);
            assert_eq!(ASKED.load(Ordering::Relaxed), asked);
        }
    }
}
