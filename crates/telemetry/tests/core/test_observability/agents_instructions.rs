//! The instructions on the span of a run.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{AgentExt as _, ChatOptions, Delivery};
use serde_json::{Value, json};

use super::agents::{only_span, read};
use super::small_agent::SmallAgent;
use super::{BASELINE, Probe, SENSITIVE};

fn more(text: Option<&str>) -> ChatOptions {
    ChatOptions {
        instructions: text.map(Into::into),
        ..ChatOptions::default()
    }
}

/// Runs with instructions of the agent and of the run. It gives the ones on the span and the messages on it.
async fn told(
    own: Option<&str>,
    run: Option<&str>,
    messages: Vec<Message>,
    delivery: Delivery,
) -> (Option<Value>, Value) {
    let probe = Probe::new(SENSITIVE);
    let mut agent = SmallAgent::new();
    agent.options.instructions = own.map(Into::into);
    let run = agent
        .run(messages)
        .options(more(run))
        .value(probe.telemetry.clone());
    if delivery == Delivery::Streamed {
        assert_eq!(read(run.stream()).await.0.len(), 2);
    } else {
        run.await.unwrap();
    }
    let span = only_span(&probe);
    let input = span.json(names::INPUT_MESSAGES).unwrap();
    (span.json(names::SYSTEM_INSTRUCTIONS), input)
}

fn hello() -> Vec<Message> {
    vec![Message::user("Test message")]
}

/// Both texts are there, one after the other, in one part.
fn has_both(instructions: Option<Value>, own: &str, run: &str) {
    let instructions = instructions.unwrap();
    assert_eq!(instructions.as_array().unwrap().len(), 1);
    assert_eq!(instructions[0]["content"], format!("{own}\n{run}"));
}

#[tokio::test]
async fn test_agent_instructions_from_default_options() {
    let own = "Default system instructions.";
    let (instructions, input) = told(Some(own), None, hello(), Delivery::Whole).await;
    assert_eq!(
        instructions,
        Some(json!([{"type": "text", "content": own}]))
    );
    assert_eq!(input.as_array().unwrap().len(), 1);
    assert_eq!(input[0]["role"], "user");
}

#[tokio::test]
async fn test_agent_instructions_preserve_system_messages_in_history() {
    let own = "Default system instructions.";
    let system = Message::new(Role::SYSTEM, vec![Content::text("Original system message")]);
    let messages = vec![system, Message::user("Test message")];
    let (instructions, input) = told(Some(own), None, messages, Delivery::Whole).await;
    assert_eq!(
        instructions,
        Some(json!([{"type": "text", "content": own}]))
    );
    let text = |place: usize| (&input[place]["role"], &input[place]["parts"][0]["content"]);
    assert_eq!(input.as_array().unwrap().len(), 2);
    assert_eq!(
        text(0),
        (&json!("system"), &json!("Original system message"))
    );
    assert_eq!(text(1), (&json!("user"), &json!("Test message")));
}

#[tokio::test]
async fn test_agent_instructions_from_options_override() {
    let run = "Override instructions.";
    let (instructions, _) = told(None, Some(run), hello(), Delivery::Whole).await;
    assert_eq!(
        instructions,
        Some(json!([{"type": "text", "content": run}]))
    );
}

#[tokio::test]
async fn test_agent_instructions_merged_from_default_and_options() {
    let (own, run) = ("Default instructions.", "Additional instructions.");
    let (instructions, _) = told(Some(own), Some(run), hello(), Delivery::Whole).await;
    has_both(instructions, own, run);
}

#[tokio::test]
async fn test_agent_streaming_instructions_from_default_options() {
    let own = "Default streaming instructions.";
    let (instructions, _) = told(Some(own), None, hello(), Delivery::Streamed).await;
    assert_eq!(
        instructions,
        Some(json!([{"type": "text", "content": own}]))
    );
}

#[tokio::test]
async fn test_agent_streaming_instructions_merged_from_default_and_options() {
    let (own, run) = ("Default instructions.", "Stream override.");
    let (instructions, _) = told(Some(own), Some(run), hello(), Delivery::Streamed).await;
    has_both(instructions, own, run);
}

#[tokio::test]
async fn test_agent_no_instructions_in_default_or_options() {
    let (instructions, _) = told(None, None, hello(), Delivery::Whole).await;
    assert_eq!(instructions, None);
}

/// The baseline has no attribute for instructions, so a run writes none.
#[tokio::test]
async fn test_baseline_semconv_skips_current_agent_system_instruction_checks() {
    let probe = Probe::new(BASELINE);
    let mut agent = SmallAgent::new();
    agent.options.instructions = Some("You are a helpful assistant.".into());
    agent
        .run("Hello")
        .value(probe.telemetry.clone())
        .await
        .unwrap();
    assert_eq!(only_span(&probe).get(names::SYSTEM_INSTRUCTIONS), None);
    assert!(!probe.recording.everything().contains("helpful assistant"));
}
