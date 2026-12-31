use std::sync::Arc;

use agent_framework_clients::{DecisionDefinition, UnansweredQuestions};
use agent_framework_core::decision::{
    DecisionAnswer, DecisionKind, DecisionOptions, DecisionRequest, DecisionResponse,
    UnansweredReason,
};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, UsageDetails};
use agent_framework_core::{Json, Tool, ToolContext, ToolError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::decisions::{Category, Service, Ticket, category};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct TicketAnalysis {
    category: Category,
    refund: f64,
}

fn definition() -> DecisionDefinition<TicketAnalysis> {
    let definition = DecisionDefinition::builder().choice("category");
    definition.binary("refund").build().unwrap()
}

/// The right answers, with more data of the service.
fn answers(first: DecisionAnswer, second: DecisionAnswer) -> DecisionResponse {
    let mut response = DecisionResponse::new(vec![first, second]);
    response.model = Some("test-model".to_owned());
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 7);
    response.usage = Some(usage.with(UsageDetails::OUTPUT, 2));
    let evidence = ("evidence".to_owned(), "retained".into());
    response.additional_properties = JsonMap::from_iter([evidence]);
    response
}

fn refund() -> DecisionAnswer {
    DecisionAnswer::binary("refund", 0.25).unwrap()
}

/// A service that answers both questions.
fn good() -> Service {
    Service::new(|_| Ok(answers(category("category"), refund())))
}

/// Answers to another question, and with a candidate that nobody asked for.
fn mismatches() -> [Service; 2] {
    let other = || DecisionAnswer::choice("category", "unrelated", [("unrelated", 1.0)]).unwrap();
    [
        Service::new(|_| Ok(answers(category("different-question"), refund()))),
        Service::new(move |_| Ok(answers(other(), refund()))),
    ]
}

/// What the result has, and nothing more.
fn tool(service: &Arc<Service>) -> Tool {
    let (client, options) = (Arc::clone(service), DecisionOptions::new());
    definition().into_tool::<Ticket>("EvaluateDecision", "Evaluate the ticket.", client, options)
}

async fn call(tool: &Tool, arguments: Value) -> Result<Value, ToolError> {
    let Value::Object(arguments) = arguments else {
        panic!("{arguments}")
    };
    let output = tool.invoke(arguments, ToolContext::default()).await?;
    let text = output[0].as_text().unwrap();
    Ok(serde_json::from_str(text).unwrap())
}

fn with_state() -> Value {
    json!({"state": {"message": "Please review this account issue."}})
}

fn failure(result: Result<Value, ToolError>) -> Error {
    match result {
        Err(ToolError::Failed(error)) => error,
        other => panic!("{other:?}"),
    }
}

/// A tool that the program wrote itself around a decision. `record` gets the whole response.
fn own_tool(
    service: &Arc<Service>,
    record: impl Fn(&DecisionResponse) -> Result<(), Error> + Send + Sync + 'static,
) -> Tool {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct WithMetadata {
        result: TicketAnalysis,
        model_id: Option<String>,
        usage: Option<UsageDetails>,
    }
    #[derive(Deserialize, JsonSchema)]
    struct Arguments {
        /// The ticket to classify.
        ticket: Ticket,
    }
    let parts = Arc::new((definition(), Arc::clone(service), record));
    let run = move |arguments: Arguments| {
        let parts = Arc::clone(&parts);
        async move {
            let (definition, client, record) = &*parts;
            let request = definition.request().state(arguments.ticket)?;
            let options = DecisionOptions::new();
            let decision = definition.decide(client, &request, &options).await?;
            record(&decision.response)?;
            Ok::<_, Error>(Json(WithMetadata {
                result: decision.value,
                model_id: decision.response.model,
                usage: decision.response.usage,
            }))
        }
    };
    let name = "analyze_support_ticket";
    Tool::new(name, "Annotate one support ticket.", run)
}

fn with_ticket() -> Value {
    json!({"ticket": {"message": "The product is unavailable and I need help."}})
}

#[tokio::test]
async fn ai_function_factory_uses_annotated_method_and_typed_decision_definition() {
    let service = Arc::new(good());
    let tool = own_tool(&service, |_| Ok(()));
    assert_eq!(tool.name(), "analyze_support_ticket");
    let schema = &tool.spec().parameters;
    let description = &schema["properties"]["ticket"]["description"];
    assert_eq!(*description, "The ticket to classify.");
    assert_eq!(schema["required"], json!(["ticket"]));

    let output = call(&tool, with_ticket()).await.unwrap();
    let expected = json!({"category": "Technical", "refund": 0.25});
    assert_eq!(output["result"], expected);
    let state = json!({"message": "The product is unavailable and I need help."});
    assert_eq!(service.request().state, Some(state));
}

/// In Rust the program gives the name and the description, because an agent can have several of these tools.
#[tokio::test]
async fn as_ai_function_exposes_state_and_returns_only_the_result() {
    let service = Arc::new(good());
    let tool = tool(&service);
    assert_eq!(tool.name(), "EvaluateDecision");
    let schema = &tool.spec().parameters;
    let names: Vec<_> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["state"]);
    let description = &schema["properties"]["state"]["description"];
    let expected = "The application state for the declared decision.";
    assert_eq!(*description, expected);
    assert_eq!(schema["required"], json!(["state"]));

    // No usage, no model and no other data of the service.
    let output = call(&tool, with_state()).await.unwrap();
    let expected = json!({"category": "Technical", "refund": 0.25});
    assert_eq!(output, expected);
    let request = service.request();
    let state = json!({"message": "Please review this account issue."});
    assert_eq!(request.state, Some(state));
    assert_eq!(request.contents, []);
}

#[test]
fn as_ai_function_state_schema_matches_non_nullable_parameter_schema() {
    #[derive(Serialize, Deserialize, JsonSchema)]
    struct Triage {
        message: String,
        notes: Option<String>,
        priority: i32,
    }
    #[derive(Deserialize, JsonSchema)]
    struct Own {
        #[expect(dead_code, reason = "only its schema counts")]
        state: Triage,
    }
    let (service, options) = (good(), DecisionOptions::new());
    let tool = definition().into_tool::<Triage>("decide", "Decides.", service, options);
    let mut schema = Value::clone(&tool.spec().parameters);
    let state = schema["properties"]["state"].as_object_mut().unwrap();
    state.remove("description");
    let own = Tool::new("own", "By hand.", async |_: Own| "done");
    let own = &own.spec().parameters;
    assert_eq!(schema["properties"], own["properties"]);
    assert_eq!(schema["$defs"], own["$defs"]);
    let fields = &schema["$defs"]["Triage"]["properties"];
    assert_eq!(fields["message"]["type"], "string");
    assert_eq!(fields["notes"]["type"], json!(["string", "null"]));
}

/// The type of the state says whether it can be nothing.
#[tokio::test]
async fn as_ai_function_sends_json_null_state_argument_as_json_null_state() {
    let service = Arc::new(good());
    let (client, options) = (Arc::clone(&service), DecisionOptions::new());
    let tool = definition().into_tool::<Option<Ticket>>("decide", "Decides.", client, options);
    call(&tool, json!({"state": null})).await.unwrap();
    assert_eq!(service.request().state, Some(Value::Null));

    let refused = call(&self::tool(&service), json!({"state": null})).await;
    assert!(matches!(refused, Err(ToolError::InvalidArguments(_))));
    assert_eq!(service.seen().len(), 1);
}

#[tokio::test]
async fn as_ai_function_preserves_factory_options_and_clones_decision_options_per_invocation() {
    let service = Arc::new(good());
    let options = DecisionOptions::new().model("configured-model");
    let client = Arc::clone(&service);
    let tool = definition().into_tool::<Ticket>("custom_decision", "Custom.", client, options);
    assert_eq!(tool.name(), "custom_decision");
    assert_eq!(tool.spec().description, "Custom.");
    for _ in 0..2 {
        call(&tool, with_state()).await.unwrap();
    }
    let seen = service.seen();
    let models = seen.iter().map(|(_, options)| options.model.as_deref());
    assert_eq!(models.collect::<Vec<_>>(), [Some("configured-model"); 2]);
}

#[tokio::test]
async fn as_ai_function_propagates_provider_and_cancellation_failures() {
    for kind in [ErrorKind::TimedOut, ErrorKind::Cancelled] {
        let service = Service::new(move |_| Err(Error::new(kind, "provider failed")));
        let service = Arc::new(service);
        let error = failure(call(&tool(&service), with_state()).await);
        assert_eq!(error.kind(), kind);
        assert_eq!(error.message(), "provider failed");
        assert_eq!(service.seen().len(), 1);
    }
}

#[tokio::test]
async fn as_ai_function_rejects_mismatched_responses_before_returning_a_result() {
    for service in mismatches() {
        let service = Arc::new(service);
        let error = failure(call(&tool(&service), with_state()).await);
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert_eq!(service.seen().len(), 1);
    }
}

#[tokio::test]
async fn as_ai_function_propagates_unanswered_bound_question() {
    let service = Arc::new(Service::new(|_| {
        let reason = UnansweredReason::refusal();
        let refund = DecisionAnswer::unanswered("refund", DecisionKind::Binary, reason)?;
        Ok(answers(category("category"), refund))
    }));
    let error = failure(call(&tool(&service), with_state()).await);
    let questions: &UnansweredQuestions = error.detail().unwrap();
    assert_eq!(questions.ids, ["refund"]);
    let response: &DecisionResponse = error.detail().unwrap();
    assert_eq!(response.answers.len(), 2);
}

#[tokio::test]
async fn ai_function_factory_can_return_result_and_record_response_per_invocation() {
    let service = Arc::new(good());
    let recorded = Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = Arc::clone(&recorded);
    let tool = own_tool(&service, move |response| {
        record.lock().unwrap().push(response.clone());
        Ok(())
    });
    let output = call(&tool, with_ticket()).await.unwrap();
    let expected = json!({
        "result": {"category": "Technical", "refund": 0.25},
        "modelId": "test-model",
        "usage": {"input_token_count": 7, "output_token_count": 2},
    });
    assert_eq!(output, expected);
    let recorded = recorded.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].additional_properties["evidence"], "retained");
}

/// The failures of the service are in the tests of `into_tool`. Here the program itself fails after the answer.
#[tokio::test]
async fn ai_function_factory_propagates_cancellation_provider_and_host_failures() {
    let service = Arc::new(good());
    let lost = || Error::new(ErrorKind::Storage, "host recording failed");
    let tool = own_tool(&service, move |_| Err(lost()));
    let error = failure(call(&tool, with_ticket()).await);
    assert_eq!(error.message(), "host recording failed");

    let timed_out = |_: &DecisionRequest| Err(Error::new(ErrorKind::TimedOut, "provider failed"));
    let service = Arc::new(Service::new(timed_out));
    let tool = own_tool(&service, |_| panic!("no answer"));
    let error = failure(call(&tool, with_ticket()).await);
    assert_eq!(error.kind(), ErrorKind::TimedOut);
}

#[tokio::test]
async fn ai_function_factory_rejects_response_correlation_before_result_mapping() {
    for service in mismatches() {
        let service = Arc::new(service);
        let tool = own_tool(&service, |_| panic!("the response does not fit"));
        failure(call(&tool, with_ticket()).await);
        assert_eq!(service.seen().len(), 1);
    }
}
