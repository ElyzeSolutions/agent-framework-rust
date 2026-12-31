use agent_framework_core::ChatOptions;
use agent_framework_hosting::options::set_option;
use serde_json::{Value, json};

fn set(name: &str, value: &Value) -> Result<ChatOptions, &'static str> {
    let mut options = ChatOptions::default();
    set_option(&mut options, name, value).map(|()| options)
}

#[test]
fn a_whole_number_can_have_a_point() {
    assert_eq!(set("max_tokens", &json!(3.0)).unwrap().max_tokens, Some(3));
    assert_eq!(set("seed", &json!(-7.0)).unwrap().seed, Some(-7));
    for value in [json!(3.5), json!(0), json!(-1), json!(1e300), json!("3")] {
        assert!(set("max_tokens", &value).is_err(), "{value}");
    }
}

#[test]
fn an_error_never_repeats_the_value() {
    let secret = json!("secret-value");
    for name in [
        "store",
        "temperature",
        "seed",
        "max_tokens",
        "tools",
        "metadata",
    ] {
        let error = set(name, &secret).unwrap_err();
        assert!(!error.contains("secret"), "{name}: {error}");
    }
}

#[test]
fn an_option_without_a_field_goes_to_the_model_as_it_is() {
    let options = set("reasoning_effort", &json!("low")).unwrap();
    assert_eq!(options.extra["reasoning_effort"], "low");
}
