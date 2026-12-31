//! Making a tool: the name, the description, the schema, and the code.

use std::sync::{Arc, Mutex};

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use super::{Nothing, Numbers, call, schema};

async fn add(numbers: Numbers) -> i64 {
    numbers.x + numbers.y
}

fn two_numbers() -> Value {
    json!({
        "properties": {"x": {"type": "integer"}, "y": {"type": "integer"}},
        "required": ["x", "y"],
        "type": "object",
    })
}

#[tokio::test]
async fn test_tool_decorator() {
    let tool = Tool::new("test_tool", "A test tool", add);
    assert_eq!(tool.name(), "test_tool");
    assert_eq!(tool.spec().description, "A test tool");
    assert_eq!(schema(&tool), two_numbers());
    assert_eq!(call(&tool, json!({"x": 1, "y": 2})).await.unwrap(), "3");
}

/// A Rust function has no name and no text that a program can read. So both are given, and the other facts have their defaults.
#[tokio::test]
async fn test_tool_decorator_without_args() {
    let tool = Tool::new("test_tool", "A simple function that adds two numbers.", add);
    assert_eq!(tool.name(), "test_tool");
    assert_eq!(
        tool.spec().description,
        "A simple function that adds two numbers."
    );
    assert_eq!(schema(&tool), two_numbers());
    assert_eq!(call(&tool, json!({"x": 1, "y": 2})).await.unwrap(), "3");
    let spec = tool.spec();
    assert!(!spec.needs_approval);
    assert_eq!((spec.max_calls, spec.max_failures), (None, None));
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Weather {
    #[schemars(description = "City name")]
    location: String,
    #[serde(default = "celsius")]
    unit: String,
}

fn celsius() -> String {
    "celsius".to_owned()
}

#[tokio::test]
async fn test_tool_decorator_with_pydantic_schema() {
    let tool = Tool::new("weather", "Get weather", async |input: Weather| {
        format!("{}: {}", input.location, input.unit)
    });
    assert_eq!(tool.name(), "weather");
    let location = &schema(&tool)["properties"]["location"];
    assert_eq!(location["description"], "City name");
    let text = call(&tool, json!({"location": "Seattle"})).await.unwrap();
    assert_eq!(text, "Seattle: celsius");
    let arguments = json!({"location": "Seattle", "unit": "fahrenheit"});
    assert_eq!(call(&tool, arguments).await.unwrap(), "Seattle: fahrenheit");
}

#[tokio::test]
async fn test_tool_decorator_with_json_schema_dict() {
    let json_schema = json!({
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "Search query"},
            "max_results": {"type": "integer", "default": 10},
        },
        "required": ["query"],
    });
    let search = async |arguments: JsonMap, _| {
        let query = arguments["query"].as_str().unwrap_or_default().to_owned();
        let most = arguments.get("max_results").and_then(Value::as_i64);
        format!("Searching for: {query} (max {})", most.unwrap_or(10))
    };
    let tool = Tool::with_schema("search", "Search tool", json_schema.clone(), search);
    assert_eq!(*tool.spec().parameters, json_schema);
    let text = call(&tool, json!({"query": "hello"})).await.unwrap();
    assert_eq!(text, "Searching for: hello (max 10)");
}

#[tokio::test]
async fn test_tool_decorator_with_json_schema_preserves_custom_properties() {
    let json_schema = json!({
        "type": "object",
        "properties": {
            "priority": {
                "type": "string",
                "enum": ["low", "medium", "high"],
                "x-custom-field": "custom-value",
            },
        },
        "required": ["priority"],
        "additionalProperties": false,
    });
    let process = async |arguments: JsonMap, _| arguments["priority"].clone();
    let tool = Tool::with_schema("process", "Process tool", json_schema, process);
    let schema = &tool.spec().parameters;
    assert_eq!(schema["additionalProperties"], json!(false));
    let priority = &schema["properties"]["priority"];
    assert_eq!(priority["x-custom-field"], "custom-value");
}

#[tokio::test]
async fn test_tool_decorator_schema_none_default() {
    let tool = Tool::new("adder", "", add);
    assert_eq!(tool.name(), "adder");
    assert_eq!(schema(&tool), two_numbers());
    assert_eq!(call(&tool, json!({"x": 1, "y": 2})).await.unwrap(), "3");
}

#[tokio::test]
async fn test_tool_decorator_with_schema_invoke() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct CalcInput {
        a: i64,
        b: i64,
    }
    let tool = Tool::new("calc", "Calculator", async |input: CalcInput| {
        input.a + input.b
    });
    assert_eq!(call(&tool, json!({"a": 3, "b": 7})).await.unwrap(), "10");
}

/// The function reads two texts without a description. The schema that the program gives says more, and it is the one that counts.
#[test]
fn test_tool_decorator_with_schema_overrides_annotations() {
    let detailed = json!({
        "type": "object",
        "properties": {
            "location": {"type": "string", "description": "The city and state"},
            "unit": {"type": "string", "description": "Temperature unit", "default": "celsius"},
        },
        "required": ["location"],
    });
    let weather = async |input: Weather, _| format!("{}: {}", input.location, input.unit);
    let tool = Tool::with_schema("get_weather", "", detailed, weather);
    let properties = &tool.spec().parameters["properties"];
    assert_eq!(properties["location"]["description"], "The city and state");
    assert_eq!(properties["unit"]["description"], "Temperature unit");
}

#[tokio::test]
async fn test_tool_without_args() {
    let three = async |_: Nothing| 1 + 2;
    let tool = Tool::new(
        "test_tool",
        "A simple function that adds two numbers.",
        three,
    );
    assert_eq!(schema(&tool), json!({"properties": {}, "type": "object"}));
    assert_eq!(call(&tool, json!({})).await.unwrap(), "3");
}

#[tokio::test]
async fn test_tool_decorator_with_async() {
    let tool = Tool::new(
        "async_test_tool",
        "An async test tool",
        async |input: Numbers| {
            tokio::task::yield_now().await;
            input.x + input.y
        },
    );
    assert_eq!(tool.name(), "async_test_tool");
    assert_eq!(tool.spec().description, "An async test tool");
    assert_eq!(schema(&tool), two_numbers());
    assert_eq!(call(&tool, json!({"x": 1, "y": 2})).await.unwrap(), "3");
}

/// A method in Rust: the tool holds a shared object.
#[tokio::test]
async fn test_tool_decorator_in_class() {
    struct MyTools {
        start: i64,
    }
    impl MyTools {
        fn add(&self, numbers: &Numbers) -> i64 {
            self.start + numbers.x + numbers.y
        }
    }
    let tools = Arc::new(MyTools { start: 0 });
    let tool = Tool::new("test_tool", "A test tool", move |numbers: Numbers| {
        let tools = Arc::clone(&tools);
        async move { tools.add(&numbers) }
    });
    assert_eq!(tool.name(), "test_tool");
    assert_eq!(tool.spec().description, "A test tool");
    assert_eq!(schema(&tool), two_numbers());
    assert_eq!(call(&tool, json!({"x": 1, "y": 2})).await.unwrap(), "3");
}

#[derive(Default)]
struct Counter {
    value: i64,
    log: Vec<String>,
}

#[tokio::test]
async fn test_tool_decorator_shared_state() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Increment {
        amount: i64,
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Multiply {
        factor: i64,
    }

    let counter = Arc::new(Mutex::new(Counter {
        value: 10,
        log: Vec::new(),
    }));
    let shared = Arc::clone(&counter);
    let increment = Tool::new(
        "increment",
        "Increment the counter",
        move |input: Increment| {
            let mut counter = shared.lock().unwrap();
            counter.value += input.amount;
            counter.log.push(format!("increment({})", input.amount));
            std::future::ready(format!(
                "Counter incremented by {}. New value: {}",
                input.amount, counter.value
            ))
        },
    );
    let shared = Arc::clone(&counter);
    let get_value = Tool::new(
        "get_value",
        "Get the current counter value",
        move |_: Nothing| {
            let mut counter = shared.lock().unwrap();
            counter.log.push("get_value()".to_owned());
            std::future::ready(format!("Current counter value: {}", counter.value))
        },
    );
    let shared = Arc::clone(&counter);
    let multiply = Tool::new(
        "multiply",
        "Multiply the counter",
        move |input: Multiply| {
            let mut counter = shared.lock().unwrap();
            counter.value *= input.factor;
            counter.log.push(format!("multiply({})", input.factor));
            std::future::ready(format!(
                "Counter multiplied by {}. New value: {}",
                input.factor, counter.value
            ))
        },
    );

    for (tool, arguments, text, value) in [
        (
            &increment,
            json!({"amount": 5}),
            "Counter incremented by 5. New value: 15",
            15,
        ),
        (&get_value, json!({}), "Current counter value: 15", 15),
        (
            &multiply,
            json!({"factor": 3}),
            "Counter multiplied by 3. New value: 45",
            45,
        ),
        (&get_value, json!({}), "Current counter value: 45", 45),
        (
            &increment,
            json!({"amount": 10}),
            "Counter incremented by 10. New value: 55",
            55,
        ),
    ] {
        assert_eq!(call(tool, arguments).await.unwrap(), text);
        assert_eq!(counter.lock().unwrap().value, value);
    }
    assert_eq!(
        counter.lock().unwrap().log,
        [
            "increment(5)",
            "get_value()",
            "multiply(3)",
            "get_value()",
            "increment(10)"
        ]
    );
    let one = |name: &str| json!({"properties": {name: {"type": "integer"}}, "required": [name], "type": "object"});
    assert_eq!(schema(&increment), one("amount"));
    assert_eq!(schema(&multiply), one("factor"));
    assert_eq!(
        schema(&get_value),
        json!({"properties": {}, "type": "object"})
    );
}
