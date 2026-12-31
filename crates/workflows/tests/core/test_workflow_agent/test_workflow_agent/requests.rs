//! The workflow asks the caller.

use agent_framework_core::types::{
    AgentResponse, Arguments, Content, FunctionCall, JsonMap, Message, Result,
};
use agent_framework_workflows::{
    Context, DataType, Executor, Memory, RequestInfo, RequestInfoArguments, Workflow,
    WorkflowAgent, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::{agent, live, result, says, simple, whole};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Handoff {
    target_agent: String,
    reason: String,
}

impl WorkflowData for Handoff {
    fn data_type() -> DataType {
        DataType::named("handoff_request")
    }
}

fn overflow() -> Handoff {
    Handoff {
        target_agent: "helper".into(),
        reason: "overflow".into(),
    }
}

/// Asks this question with this id, and yields a text about the answer.
fn asking<Q: WorkflowData, A: WorkflowData>(
    id: &str,
    question: Q,
    tell: fn(Q, A) -> String,
) -> Executor {
    let own = id.to_owned();
    let build = Executor::builder("requester");
    let build = build.on(move |_: Vec<Message>, ctx: Context| {
        ctx.ask_with_id::<Q, A>(&own, question.clone());
        async { Ok(()) }
    });
    let build = build.on_answer(
        move |question: Q, answer: A, ctx: Context<(), AgentResponse>| {
            ctx.output(AgentResponse::from(says(&tell(question, answer))));
            async { Ok(()) }
        },
    );
    build.build().unwrap()
}

fn alone(executor: &Executor) -> Workflow {
    WorkflowBuilder::new(executor).build().unwrap()
}

/// The one call in the answer.
fn call(answer: &AgentResponse) -> FunctionCall {
    let contents = answer.messages.iter().flat_map(|one| &one.contents);
    let calls: Vec<_> = contents.filter_map(Content::as_function_call).collect();
    let [call] = &*calls else {
        panic!("one call: {answer:?}");
    };
    FunctionCall::clone(call)
}

fn arguments(call: &FunctionCall) -> Result<RequestInfoArguments> {
    call.arguments_map().try_into()
}

#[tokio::test]
async fn test_end_to_end_request_info_handling() {
    let start = simple("simple", "SimpleResponse", false);
    let tell = |_: String, answer: String| format!("Request completed with response: {answer}");
    let asks = asking("ask-1", "Mock request data".to_owned(), tell);
    let build = WorkflowBuilder::new(&start).edge(&start, &asks);
    let workflow = build.build().unwrap();
    let agent = agent(&workflow);
    let (_, answer) = live(&agent, "Start request").await;
    let call = call(&answer);
    assert_eq!(call.name, WorkflowAgent::REQUEST_FUNCTION);
    let map = call.arguments_map();
    assert_eq!(map["request_event"]["type"], "request_info");
    assert_eq!(map["request_event"]["response_type"], "string");
    let read = arguments(&call).unwrap();
    assert_eq!(read.request_id, call.call_id);
    let question: Option<String> = read.request_event.data.get();
    assert_eq!(question.as_deref(), Some("Mock request data"));
    assert_eq!(read.request_event.response_type, String::data_type());
    assert_eq!(workflow.open_requests()[0].request_id, call.call_id);

    let next = result(&call.call_id, "Mock response to request info");
    let answer = whole(&agent, next).await;
    let expected = "Request completed with response: Mock response to request info";
    assert_eq!(answer.text(), expected);
    assert_eq!(workflow.open_requests(), []);
}

#[tokio::test]
async fn test_oauth_consent_request_remains_specialized_content() {
    let consent = Content::consent_request("https://example.com/consent");
    let asks = asking("oauth-consent", consent.clone(), |_, _: Content| {
        String::new()
    });
    let answer = whole(&agent(&alone(&asks)), "Connect my account").await;
    let requests: Vec<_> = answer.user_input_requests().collect();
    assert_eq!(requests, [&consent]);
}

#[tokio::test]
async fn test_request_info_dataclass_arguments_are_serialized_when_content_is_created() {
    let asks = asking("request_123", overflow(), |_, _: String| String::new());
    let call = call(&whole(&agent(&alone(&asks)), "go").await);
    assert_eq!(call.call_id, "request_123");
    let event = &call.arguments_map()["request_event"];
    assert_eq!(event["type"], "request_info");
    assert_eq!(event["request_id"], "request_123");
    assert_eq!(event["source_executor_id"], "requester");
    assert_eq!(event["response_type"], "string");
    let data = json!({"target_agent": "helper", "reason": "overflow"});
    assert_eq!(event["data"]["value"], data);
    let read = arguments(&call).unwrap();
    assert_eq!(read.request_id, "request_123");
    assert_eq!(read.request_event.data.get(), Some(overflow()));
    assert_eq!(read.request_event.response_type, String::data_type());
}

#[tokio::test]
async fn test_request_info_arguments_roundtrip_none_request_data() {
    let asks = asking("request_123", Value::Null, |_, _: Value| String::new());
    let call = call(&whole(&agent(&alone(&asks)), "go").await);
    let read = arguments(&call).unwrap();
    assert_eq!(read.request_id, "request_123");
    assert_eq!(read.request_event.data.get(), Some(Value::Null));
    assert_eq!(read.request_event.response_type, DataType::Any);
}

#[test]
fn test_request_info_function_args_from_dict_accepts_explicit_allowed_types() {
    let event = json!({
        "type": "request_info",
        "data": {"type": "handoff_request", "value": overflow()},
        "request_id": "request-123",
        "source_executor_id": "review_gateway",
        "response_type": "boolean",
    });
    let mut map = JsonMap::from_iter([
        ("request_id".to_owned(), json!("request-123")),
        ("request_event".to_owned(), event),
    ]);
    let read = RequestInfoArguments::try_from(map.clone()).unwrap();
    assert_eq!(read.request_event.data.get(), Some(overflow()));
    assert_eq!(read.request_event.response_type, bool::data_type());

    map.insert("request_id".into(), json!(""));
    let error = RequestInfoArguments::try_from(map.clone()).unwrap_err();
    assert!(error.message().contains("cannot be empty"));
    map.remove("request_id");
    let error = RequestInfoArguments::try_from(map).unwrap_err();
    assert!(error.message().contains("are required"));
}

fn approval(id: &str, tool: &str) -> Content {
    let arguments = JsonMap::from_iter([("path".to_owned(), json!("/tmp/x"))]);
    let call = FunctionCall::new(id, tool, Arguments::Map(arguments));
    Content::approval_request(id, call)
}

/// Asks for an approval in its own words.
fn approving(request: &Content, id: &str) -> Workflow {
    let tell = |question: Content, answer: Content| {
        let response = answer.as_approval_response().unwrap().clone();
        let request = question.as_approval_request().unwrap().clone();
        assert_eq!(response.id, request.id);
        let call = request.function_call.as_function_call().unwrap();
        format!("{} approved={}", call.name, response.approved)
    };
    alone(&asking(id, request.clone(), tell))
}

#[tokio::test]
async fn test_process_request_info_event_passes_through_function_approval_request() {
    let request = approval("approval-passthrough-1", "delete_file");
    let agent = agent(&approving(&request, "approval-passthrough-1"));
    let answer = whole(&agent, "go").await;
    assert_eq!(answer.messages[0].contents, [request]);
    assert!(answer.messages[0].contents[0].user_input_request);
    let author = answer.messages[0].author_name.as_deref();
    assert_eq!(author, Some("requester"));
    let event: Option<&RequestInfo> = answer.messages[0].raw.get();
    assert_eq!(event.unwrap().request_id, "approval-passthrough-1");
}

/// The whole way of one decision.
async fn decide(id: &str, tool: &str, approved: bool) {
    let request = approval(id, tool);
    let workflow = approving(&request, id);
    let agent = agent(&workflow);
    let answer = whole(&agent, "please do it").await;
    let forwarded: Vec<_> = answer.user_input_requests().collect();
    assert_eq!(forwarded, [&request]);
    assert_eq!(workflow.open_requests()[0].request_id, id);
    let response = request.to_approval_response(approved).unwrap();
    let answer = whole(&agent, response).await;
    assert_eq!(answer.text(), format!("{tool} approved={approved}"));
    assert_eq!(workflow.open_requests(), []);
}

#[tokio::test]
async fn test_extract_function_responses_passes_through_approval_response_approved() {
    decide("approval-response-approved-1", "delete_file", true).await;
}

#[tokio::test]
async fn test_extract_function_responses_passes_through_approval_response_denied() {
    decide("approval-response-denied-1", "send_email", false).await;
}

#[tokio::test]
async fn test_function_approval_request_flows_end_to_end_approved() {
    decide("e2e-approval-1", "delete_file", true).await;
}

#[tokio::test]
async fn test_function_approval_request_flows_end_to_end_denied() {
    decide("e2e-approval-deny-1", "send_email", false).await;
}

#[tokio::test]
async fn test_request_info_non_approval_flows_end_to_end() {
    let captured = Memory::<Vec<(Handoff, String)>>::default();
    let own = captured.clone();
    let build = Executor::builder("handoff_requester");
    let build = build.on(|_: Vec<Message>, ctx: Context| async move {
        ctx.ask::<_, String>(overflow());
        Ok(())
    });
    let build = build.on_answer(
        move |question: Handoff, answer: String, ctx: Context<(), AgentResponse>| {
            own.with(|all| all.push((question.clone(), answer.clone())));
            let text = format!("handoff to {}: {answer}", question.target_agent);
            ctx.output(AgentResponse::from(says(&text)));
            async { Ok(()) }
        },
    );
    let workflow = alone(&build.build().unwrap());
    let agent = agent(&workflow);
    let call = call(&whole(&agent, "start handoff").await);
    assert_eq!(call.name, WorkflowAgent::REQUEST_FUNCTION);
    let read = arguments(&call).unwrap();
    assert_eq!(read.request_id, call.call_id);
    assert_eq!(read.request_event.data.get(), Some(overflow()));
    assert_eq!(workflow.open_requests()[0].request_id, call.call_id);
    let answer = whole(&agent, result(&call.call_id, "ok-do-it")).await;
    assert_eq!(answer.text(), "handoff to helper: ok-do-it");
    let expected = [(overflow(), "ok-do-it".to_owned())];
    assert_eq!(captured.with(|all| all.clone()), expected);
    assert_eq!(workflow.open_requests(), []);
}
