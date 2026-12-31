//! `Microsoft.Agents.AI.UnitTests/EvaluationTests.cs`

mod checks;
mod results;

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Content, ErrorKind, Message, Role};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, ResponseStream, RunRequest, StopToken, Tool,
};
use agent_framework_evaluation::{
    AgentEvaluation, Case, Check, ConversationSplit, EvalCase, EvalContext, EvalItem, Evaluator,
    ExpectedToolCall, LocalEvaluator, contains_expected_check, tool_call_args_match,
};
use serde_json::json;

fn weather_item() -> EvalItem {
    EvalItem::new(vec![
        Message::user("What is the weather?"),
        Message::assistant("The weather in Seattle is sunny and 72°F."),
    ])
}

fn two_turns() -> Vec<Message> {
    vec![
        Message::user("First question"),
        Message::assistant("First answer"),
        Message::user("Second question"),
        Message::assistant("Second answer"),
    ]
}

#[test]
fn split_conversation_no_user_turn_preserves_all_response_messages() {
    let item = EvalItem::new(vec![
        Message::system("Report the state of the batch."),
        Message::assistant("The batch completed."),
    ]);
    for split in [ConversationSplit::Full, ConversationSplit::LastTurn] {
        assert_eq!(item.split_with(&split), (&[][..], item.conversation()));
    }
}

#[test]
fn eval_item_conversation_constructor_full_splitter_extracts_from_first_user() {
    let item = EvalItem::new(two_turns()).with_split(ConversationSplit::Full);
    assert_eq!(item.query(), "First question");
    assert_eq!(item.response(), "First answer Second answer");
}

#[test]
fn split_custom_splitter_works_as_item_property() {
    let item = EvalItem::new(two_turns()).with_split(|messages: &[Message]| {
        let is_answer = |message: &Message| message.role == Role::ASSISTANT;
        messages.iter().position(is_answer).unwrap_or(0)
    });
    assert_eq!(item.split_messages().0.len(), 1);
    assert_eq!(item.response(), "First answer Second answer");
}

#[test]
fn per_turn_items_propagates_tools_and_context() {
    let context: Arc<str> = "Weather database".into();
    let items = EvalItem::per_turn(two_turns()).into_iter();
    let items: Vec<_> = items
        .map(|it| it.with_context(Arc::clone(&context)))
        .collect();
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .all(|item| item.context.as_ref() == Some(&context))
    );
}

#[tokio::test]
async fn local_evaluator_with_cancelled_token_throws_operation_canceled_exception_async() {
    let stop = StopToken::new();
    stop.stop("enough");
    let context = EvalContext::new("test").with_stop(&stop);
    let local = LocalEvaluator::new([Check::new("check", |_| true)]);
    let error = local
        .evaluate(&[weather_item()], &context)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
}

/// Answers with a tool call, and remembers the questions.
struct Forecaster {
    info: AgentInfo,
    tool: Tool,
    questions: Mutex<Vec<String>>,
}

impl Forecaster {
    fn new() -> Self {
        Self {
            info: AgentInfo::default(),
            tool: Tool::declaration("get_forecast", "", json!({"type": "object"})),
            questions: Mutex::default(),
        }
    }
}

impl Agent for Forecaster {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn tools(&self) -> Vec<Tool> {
        vec![self.tool.clone()]
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let texts: Vec<_> = request.input.iter().map(Message::text).collect();
        let question = texts.join("|");
        let output = if question.starts_with("Seattle") {
            "Sunny"
        } else {
            "Rainy"
        };
        self.questions.lock().unwrap().push(question);
        let call = Content::function_call("call-1", "get_forecast", "");
        let answer = AgentResponse::new(vec![
            Message::new(Role::ASSISTANT, vec![call]),
            Message::tool(vec![Content::function_result("call-1", output)]),
            Message::assistant(output),
        ]);
        ResponseStream::generate(async move |_| Ok(answer))
    }
}

#[tokio::test]
async fn evaluate_async_with_repetitions_shares_runs_across_evaluators_async() {
    let agent = Forecaster::new();
    let tool = agent.tool.clone();
    let has_tool = Check::new("has_tool", move |item| {
        item.tools.len() == 1 && item.tools.iter().all(|other| other.is_same(&tool))
    });
    let cases = [
        ("Seattle weather?", "Sunny"),
        ("Portland weather?", "Rainy"),
    ];
    let cases = cases.map(|(query, output)| {
        let case = EvalCase::new(query).expect_output(output);
        case.expect_tool_call(ExpectedToolCall::new("get_forecast"))
    });
    let results = AgentEvaluation::new(cases)
        .agent(&agent)
        .evaluator(LocalEvaluator::new([
            contains_expected_check(Case::Ignore),
            has_tool,
        ]))
        .evaluator(LocalEvaluator::new([tool_call_args_match()]))
        .split(ConversationSplit::Full)
        .repetitions(2)
        .run()
        .await
        .unwrap();
    let asked = agent.questions.lock().unwrap().clone();
    let round = ["Seattle weather?", "Portland weather?"];
    assert_eq!(asked, [round, round].concat());
    assert_eq!(results.len(), 2);
    for result in results {
        assert!(result.all_passed(), "{:?}", result.error);
        let queries = result
            .items
            .iter()
            .map(|item| item.input_text.clone().unwrap());
        assert_eq!(queries.collect::<Vec<_>>(), asked);
    }
}

#[tokio::test]
async fn evaluate_async_with_existing_response_passes_it_to_meai_without_running_agent_async() {
    let agent = Forecaster::new();
    let answer = AgentResponse::new(vec![Message::assistant("Sunny")]);
    let case = EvalCase::new("Seattle weather?")
        .expect_output("Sunny")
        .expect_tool_call(ExpectedToolCall::new("get_forecast"))
        .answered(answer);
    let sees_all = Check::from_async("sees_all", async |item: EvalItem| {
        item.query() == "Seattle weather?"
            && item.response() == "Sunny"
            && item.expected_output.as_deref() == Some("Sunny")
            && item.expected_tool_calls == [ExpectedToolCall::new("get_forecast")]
    });
    let evaluation = AgentEvaluation::new([case]).agent(&agent).repetitions(3);
    let results = evaluation.check(sees_all).run().await.unwrap();
    assert_eq!((results[0].total(), results[0].passed()), (1, 1));
    assert!(agent.questions.lock().unwrap().is_empty());
}
