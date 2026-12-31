//! The real interpreter against hostile code. `MONTY_PROGRAM` is the path of `monty`, from `cargo install monty-runtime`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_monty::{MontyOptions, PoolRuntime, ResourceLimits};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::common::{errors, execute, provider, real, texts, with_tools};

async fn run(options: MontyOptions, code: &str) -> Vec<Content> {
    in_time(execute(&provider(real(), options).tool(), code)).await
}

fn detailed(options: MontyOptions) -> MontyOptions {
    MontyOptions {
        detailed_errors: true,
        ..options
    }
}

/// The details of the only content, which is an error.
fn failure(contents: &[Content]) -> &str {
    assert_eq!(contents.len(), 1, "{contents:?}");
    errors(contents)[0].error_details.as_deref().unwrap()
}

/// Gives back its argument, and notes it.
fn echo(seen: &Arc<Mutex<Vec<Value>>>) -> Tool {
    let seen = Arc::clone(seen);
    let schema = json!({"type": "object", "properties": {"value": {}}});
    Tool::with_schema("echo", "", schema, move |mut values: JsonMap, _| {
        let value = values.remove("value").unwrap_or_default();
        seen.lock().unwrap().push(value.clone());
        std::future::ready(agent_framework_core::Json(value))
    })
}

#[tokio::test]
async fn a_missing_program_is_an_error() {
    let runtime = Arc::new(PoolRuntime::new("/no/such/monty"));
    let tool = provider(runtime, MontyOptions::default()).tool();
    let contents = in_time(execute(&tool, "print(1)")).await;
    assert_eq!(
        failure(&contents),
        "Monty is not available, so the code did not run."
    );
}

#[tokio::test]
async fn values_go_to_a_tool_and_back_without_a_change() {
    let seen = Arc::default();
    let options = with_tools(vec![echo(&seen)]);
    let code = "
value = {'a': [1, 2.5, None, True, 'é'], 'big': 18446744073709551615, 'b': {'c': ()}}
back = await echo(value=value)
print(back == {**value, 'b': {'c': []}})
back
";
    let contents = run(options, code).await;
    let wanted = json!({"a": [1, 2.5, null, true, "é"], "big": u64::MAX, "b": {"c": []}});
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        std::slice::from_ref(&wanted)
    );
    let texts = texts(&contents);
    assert_eq!(texts[0], "True\n");
    assert_eq!(serde_json::from_str::<Value>(texts[1]).unwrap(), wanted);
}

/// The list is small in the interpreter, because it has the same list many times. As JSON it would fill the memory.
#[tokio::test]
async fn a_value_that_shares_its_parts_cannot_become_large() {
    let seen = Arc::default();
    let start = "value = 'x' * 1000\nfor _ in range(60):\n    value = [value, value]\n";
    let options = || detailed(with_tools(vec![echo(&seen)]));
    let contents = run(options(), &format!("{start}value")).await;
    assert!(failure(&contents).contains("too large"), "{contents:?}");
    let call = format!(
        "{start}try:\n    await echo(value=value)\nexcept ValueError as error:\n    print(error)"
    );
    let contents = run(options(), &call).await;
    assert_eq!(texts(&contents), ["The value is too large.\n"]);
    let deep = "value = 1\nfor _ in range(500):\n    value = [value]\nvalue";
    let contents = run(options(), deep).await;
    assert_eq!(contents.len(), 1);
    assert_eq!(errors(&contents).len(), 1, "{contents:?}");
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn memory_and_sleep_have_limits() {
    let limits = ResourceLimits {
        max_memory: Some(32 * 1024 * 1024),
        max_total_sleep: Some(Duration::from_millis(300)),
        ..ResourceLimits::default()
    };
    for code in [
        "value = 'x' * (1024 * 1024 * 1024)\nprint('done')",
        "value = []\nwhile True:\n    value.append('x' * 100_000 + str(len(value)))",
        "import time\nfor _ in range(100):\n    time.sleep(0.1)\nprint('done')",
    ] {
        let options = MontyOptions {
            limits: limits.clone(),
            ..MontyOptions::default()
        };
        let contents = run(options, code).await;
        assert_eq!(errors(&contents).len(), 1, "{contents:?}");
        assert_eq!(texts(&contents), [""; 0]);
    }
}

#[tokio::test]
async fn the_code_reaches_nothing_of_this_computer() {
    let code = "
try:
    print(open('/etc/passwd').read())
except Exception as error:
    print(type(error).__name__)
try:
    import requests
except ImportError as error:
    print(type(error).__name__)
";
    let contents = run(MontyOptions::default(), code).await;
    assert_eq!(
        texts(&contents),
        ["PermissionError\nModuleNotFoundError\n"],
        "{contents:?}"
    );
}

/// Each program starts in a new process.
#[tokio::test]
async fn nothing_of_a_program_is_left_for_the_next_one() {
    let tool = provider(real(), detailed(MontyOptions::default())).tool();
    let contents = in_time(execute(&tool, "secret = 1\nprint(secret)")).await;
    assert_eq!(texts(&contents), ["1\n"]);
    let contents = in_time(execute(&tool, "print(secret)")).await;
    assert!(failure(&contents).contains("secret"));
}
