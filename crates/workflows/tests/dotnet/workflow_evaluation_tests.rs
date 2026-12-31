//! Items from the events of a workflow.

use agent_framework_core::types::{
    AgentResponse, Content, ErrorKind, FunctionCall, FunctionResult, Message, Role,
};
use agent_framework_evaluation::{ConversationSplit, EvalItem};
use agent_framework_workflows::evaluation::{
    WorkflowCase, WorkflowEvaluation, agent_items, overall_item,
};
use agent_framework_workflows::{Context, DataValue, Executor, WorkflowBuilder, WorkflowEvent};
use serde_json::{Value, json};

use crate::evaluations::{Recorder, Speaker, chain, completed, done, invoked, output};

/// An answer of an agent that does not say what it was asked.
fn bare(answer: &str) -> WorkflowEvent {
    completed(
        "agent-1",
        done("agent-1", vec![Message::assistant(answer)], &[]),
    )
}

fn asked(question: &str) -> WorkflowEvent {
    invoked("agent-1", question.to_owned())
}

fn file(role: Role, id: &str) -> Message {
    let content: Content =
        serde_json::from_value(json!({"type": "hosted_file", "file_id": id})).unwrap();
    Message::new(role, vec![content])
}

#[test]
fn build_overall_item_infers_query_from_invocation_payload() {
    let shapes = [
        (
            Some(DataValue::new(Message::user("What's next?"))),
            "What's next?",
        ),
        (
            Some(DataValue::new(vec![Message::system("Plan the meeting.")])),
            "",
        ),
        (Some(DataValue::new(json!(42))), "42"),
        (None, ""),
    ];
    let reply = Message::assistant("Review the agenda.");
    for (invocation, query) in shapes {
        let mut events: Vec<_> = invocation
            .map(|data| invoked("planner", data))
            .into_iter()
            .collect();
        events.push(output(reply.clone()));
        let item = overall_item(&events).unwrap().unwrap();
        assert_eq!(item.query(), query);
        assert_eq!(item.response(), "Review the agenda.");
        let conversation = item.conversation();
        assert_eq!(conversation.len(), 2);
        assert_eq!(conversation[0].role, Role::USER);
        assert_eq!(conversation[0].text(), query);
        assert_eq!(conversation[1], reply);
    }
}

#[test]
fn evaluation_attachment_only_turns_use_empty_display_text() {
    let (input, answer) = (
        file(Role::USER, "file_input"),
        file(Role::ASSISTANT, "file_output"),
    );
    for is_list in [false, true] {
        let data = if is_list {
            DataValue::new(vec![input.clone()])
        } else {
            DataValue::new(input.clone())
        };
        let events = [
            invoked("reviewer", data),
            completed("reviewer", done("reviewer", vec![answer.clone()], &[])),
            output(answer.clone()),
        ];
        let agents = agent_items(&events, None).unwrap();
        for item in [
            &overall_item(&events).unwrap().unwrap(),
            &agents["reviewer"][0],
        ] {
            assert_eq!(
                (item.query(), item.response()),
                (String::new(), String::new())
            );
            assert_eq!(item.conversation(), [input.clone(), answer.clone()]);
        }
    }
}

#[test]
fn extract_agent_data_empty_events_returns_empty() {
    assert_eq!(agent_items(&[], None).unwrap().len(), 0);
}

#[test]
fn extract_agent_data_unmatched_invocation_not_included() {
    assert_eq!(agent_items(&[asked("Hello")], None).unwrap().len(), 0);
}

#[test]
fn extract_agent_data_completion_without_invocation_not_included() {
    assert_eq!(agent_items(&[bare("Response")], None).unwrap().len(), 0);
}

#[test]
fn extract_agent_data_duplicate_executor_id_last_invocation_used() {
    let events = [
        asked("First question"),
        asked("Second question"),
        bare("Answer"),
    ];
    let items = agent_items(&events, None).unwrap();
    assert_eq!(items["agent-1"].len(), 1);
    assert_eq!(items["agent-1"][0].query(), "Second question");
}

#[test]
fn extract_agent_data_multiple_rounds_for_same_executor_all_captured() {
    let events = [asked("Q1"), bare("A1"), asked("Q2"), bare("A2")];
    let items = agent_items(&events, None).unwrap();
    assert_eq!(items.len(), 1);
    let queries: Vec<_> = items["agent-1"].iter().map(EvalItem::query).collect();
    assert_eq!(queries, ["Q1", "Q2"]);
}

#[test]
fn extract_agent_data_null_data_uses_empty_string() {
    let events = [
        invoked("agent-1", Value::Null),
        completed("agent-1", done("agent-1", Vec::new(), &[])),
    ];
    let items = agent_items(&events, None).unwrap();
    assert_eq!(items["agent-1"][0].query(), "");
    assert_eq!(items["agent-1"][0].response(), "");
}

#[tokio::test]
async fn extract_agent_data_with_splitter_set_on_items() {
    // The question ends with the first message, so the second one is a part of the answer.
    let answer = vec![Message::assistant("A")];
    let answered = done("agent-1", answer, &["Q1", "Q2"]);
    let events = vec![completed("agent-1", answered), output("A".to_owned())];
    let recorder = Recorder::default();
    let workflow = chain(&[&Speaker::new("agent-1", "", Vec::new())]);
    WorkflowEvaluation::new(&workflow, [WorkflowCase::finished(events)])
        .evaluator(recorder.clone())
        .split(ConversationSplit::Full)
        .run()
        .await
        .unwrap();
    let runs = recorder.runs();
    assert_eq!(runs[0].1[0].split_messages().1.len(), 2);
    assert!(runs[1].1[0].split.is_some());
}

#[test]
fn extract_agent_data_chat_message_data_extracts_text() {
    let question = Message::user("What is the weather?");
    let events = [invoked("agent-1", question), bare("It's sunny.")];
    let items = agent_items(&events, None).unwrap();
    assert_eq!(items["agent-1"][0].query(), "What is the weather?");
    assert_eq!(items["agent-1"][0].response(), "It's sunny.");
}

#[test]
fn extract_agent_data_system_only_invocation_uses_empty_query() {
    let messages = vec![Message::system("Prepare the daily report.")];
    let events = [invoked("agent-1", messages), bare("Report prepared.")];
    let items = agent_items(&events, None).unwrap();
    let item = &items["agent-1"][0];
    assert_eq!(item.query(), "");
    assert_eq!(item.response(), "Report prepared.");
    let found: Vec<_> = item
        .conversation()
        .iter()
        .map(|one| (one.role.clone(), one.text()))
        .collect();
    let expected = [
        (Role::USER, String::new()),
        (Role::ASSISTANT, "Report prepared.".to_owned()),
    ];
    assert_eq!(found, expected);
}

#[test]
fn extract_agent_data_agent_response_data_preserves_full_messages() {
    let call = FunctionCall::new("call_1", "get_weather", r#"{"city": "Seattle"}"#);
    let result = FunctionResult::new("call_1", vec!["Sunny, 72°F".into()]);
    let answer = vec![
        Message::new(Role::ASSISTANT, vec![call.into()]),
        Message::new(Role::TOOL, vec![result.into()]),
        Message::assistant("It's sunny and 72°F in Seattle."),
    ];
    let events = [
        completed(
            "agent-1",
            done("agent-1", answer.clone(), &["What's the weather?"]),
        ),
        output(AgentResponse::new(answer)),
    ];
    let agents = agent_items(&events, None).unwrap();
    for item in [
        &agents["agent-1"][0],
        &overall_item(&events).unwrap().unwrap(),
    ] {
        let roles: Vec<_> = item
            .conversation()
            .iter()
            .map(|one| one.role.clone())
            .collect();
        assert_eq!(
            roles,
            [Role::USER, Role::ASSISTANT, Role::TOOL, Role::ASSISTANT]
        );
    }
}

#[test]
fn extract_agent_data_unknown_object_data_uses_to_string() {
    let events = [invoked("agent-1", json!(42)), output(json!(3.5))];
    let item = overall_item(&events).unwrap().unwrap();
    assert_eq!(
        (item.query(), item.response()),
        ("42".to_owned(), "3.5".to_owned())
    );
}

#[test]
fn build_overall_item_no_completed_executor_with_response_returns_null() {
    assert!(overall_item(&[asked("query")]).unwrap().is_none());
}

#[tokio::test]
async fn build_overall_item_with_final_response_and_no_expected_output_leaves_expected_output_null()
{
    let events = vec![asked("query"), bare("answer"), output("answer".to_owned())];
    let recorder = Recorder::default();
    let workflow = chain(&[&Speaker::new("agent-1", "", Vec::new())]);
    WorkflowEvaluation::new(&workflow, [WorkflowCase::finished(events)])
        .evaluator(recorder.clone())
        .only_overall()
        .run()
        .await
        .unwrap();
    let runs = recorder.runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].1[0].expected_output, None);
}

#[tokio::test]
async fn evaluate_async_with_include_overall_but_no_final_response_throws_async() {
    let quiet = Executor::function("quiet", async |_: String, _: Context| Ok(())).unwrap();
    let workflow = WorkflowBuilder::new(&quiet).build().unwrap();
    let evaluation = WorkflowEvaluation::new(&workflow, ["Hello"]);
    let evaluation = evaluation.evaluator(Recorder::default()).only_overall();
    let error = evaluation.run().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("no output"), "{error}");
}

#[tokio::test]
async fn evaluate_async_with_sequential_workflow_returns_per_agent_sub_results_async() {
    let first = Speaker::new("agent-one", "One", Vec::new());
    let second = Speaker::new("agent-two", "Two", Vec::new());
    let workflow = chain(&[&first, &second]);
    let result = workflow.run("Hello world".to_owned()).await.unwrap();
    let results = WorkflowEvaluation::new(&workflow, [&result])
        .evaluator(Recorder::default())
        .only_agents()
        .run()
        .await
        .unwrap();
    assert_eq!(results[0].sub_results.len(), 2);
    for (agent, result) in &results[0].sub_results {
        assert!(result.total() > 0, "{agent}");
    }
}
