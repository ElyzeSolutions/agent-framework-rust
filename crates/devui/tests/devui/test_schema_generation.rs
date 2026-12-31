//! Python: `devui/tests/devui/test_schema_generation.py`.

use agent_framework_core::types::Message;
use agent_framework_devui::entity::input_schema;
use agent_framework_devui::{DevUi, Entity};
use agent_framework_workflows::{
    Context, DataType, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::site::{Site, of_type};

/// Runs only so far that it asks.
fn asks<Q, A>(question: impl Fn() -> Q + Send + Sync + 'static) -> Workflow
where
    Q: WorkflowData,
    A: WorkflowData,
{
    let build = Executor::builder("test_executor").on(move |_: String, ctx: Context| {
        ctx.ask::<Q, A>(question());
        async { Ok(()) }
    });
    let build = build.on_answer(|_: Q, _: A, _: Context| async { Ok(()) });
    let start = build.build().unwrap();
    WorkflowBuilder::new(&start).name("asks").build().unwrap()
}

/// What the screen knows about the input of a workflow with this type.
async fn known_input<T: JsonSchema>() -> Value {
    let workflow = asks::<String, String>(String::new);
    let entity = Entity::workflow(workflow).id("typed").input::<T>();
    let site = Site::new(DevUi::new().entity(entity));
    let info = site.get("/v1/entities/typed/info").await.json();
    info["input_schema"].clone()
}

fn has_fields(schema: &Value, names: &[&str]) {
    for name in names {
        assert!(schema["properties"][name].is_object(), "{name}: {schema}");
    }
}

#[test]
fn test_builtin_types_schema_generation() {
    let schema = |kind: DataType| input_schema(&kind);
    assert_eq!(schema(String::data_type()), json!({ "type": "string" }));
    assert_eq!(schema(i64::data_type()), json!({ "type": "integer" }));
    let map = DataType::Map(Box::new(DataType::Any));
    assert_eq!(schema(map), json!({ "type": "object" }));
}

#[derive(JsonSchema)]
#[expect(dead_code, reason = "only the schema is used")]
struct InputData {
    text: String,
    source: String,
}

#[tokio::test]
async fn test_dataclass_schema_generation() {
    has_fields(&known_input::<InputData>().await, &["text", "source"]);
}

#[test]
fn test_chat_message_schema_generation() {
    has_fields(&input_schema(&Message::data_type()), &["text", "role"]);
}

#[test]
fn test_list_message_schema_is_simple_string() {
    let schema = input_schema(&Vec::<Message>::data_type());
    assert_eq!(schema, json!({ "type": "string" }));
}

#[derive(JsonSchema)]
#[expect(dead_code, reason = "only the schema is used")]
struct UserInput {
    /// User's name
    name: String,
    /// User's age
    age: u32,
    /// Optional email
    email: Option<String>,
}

#[tokio::test]
async fn test_pydantic_model_schema_generation() {
    let schema = known_input::<UserInput>().await;
    has_fields(&schema, &["name", "age", "email"]);
    assert_eq!(schema["properties"]["name"]["description"], "User's name");
    assert_eq!(schema["required"], json!(["name", "age"]));
}

#[derive(JsonSchema)]
#[expect(dead_code, reason = "only the schema is used")]
struct Address {
    street: String,
    city: String,
}

#[derive(JsonSchema)]
#[expect(dead_code, reason = "only the schema is used")]
struct PersonData {
    name: String,
    age: u32,
    address: Address,
}

#[tokio::test]
async fn test_nested_dataclass_schema_generation() {
    let schema = known_input::<PersonData>().await;
    has_fields(&schema, &["name", "age", "address"]);
}

/// A type without a known form gives a text field, with the name of the type.
#[test]
fn test_schema_generation_error_handling() {
    let schema = input_schema(&DataType::named("my_order"));
    let expected = json!({ "type": "string", "description": "Input type: my_order" });
    assert_eq!(schema, expected);
}

#[derive(Clone, Serialize, Deserialize)]
struct ApprovalQuestion {
    prompt: String,
}

impl WorkflowData for ApprovalQuestion {
    fn data_type() -> DataType {
        DataType::named("approval_question")
    }
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Decision {
    Approve,
    Reject,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
struct TestDecision {
    /// User's decision
    decision: Decision,
}

impl WorkflowData for TestDecision {
    fn data_type() -> DataType {
        DataType::named("test_decision")
    }
}

/// The question that the screen gets.
async fn question(change: impl FnOnce(Entity) -> Entity) -> Value {
    let ask = || ApprovalQuestion {
        prompt: "Test".to_owned(),
    };
    let entity = Entity::workflow(asks::<ApprovalQuestion, TestDecision>(ask)).id("asks");
    let site = Site::new(DevUi::new().entity(change(entity)));
    let events = site.run("asks", json!("go")).await;
    of_type(&events, "response.request_info.requested")[0].clone()
}

#[tokio::test]
async fn test_extract_response_type_from_executor() {
    let known = |entity: Entity| entity.answers::<TestDecision>("approval_question");
    let question = question(known).await;
    let decision = &question["response_schema"]["properties"]["decision"];
    assert_eq!(decision["enum"], json!(["approve", "reject"]));
    assert_eq!(decision["description"], "User's decision");
    assert_eq!(question["request_data"]["prompt"], "Test");
}

#[tokio::test]
async fn test_extract_response_type_no_match() {
    let other = |entity: Entity| entity.answers::<TestDecision>("another_question");
    let question = question(other).await;
    let expected = json!({ "type": "string", "description": "Input type: test_decision" });
    assert_eq!(question["response_schema"], expected);
}
