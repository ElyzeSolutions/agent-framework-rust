//! The answer grows as one artifact.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, MergeMode};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_foundry_hosting::MemoryStateStores;
use agent_framework_testkit::{Act, ActingAgent, agent_update, text_updates};
use serde_json::Value;

use crate::support::tools::call;
use crate::support::{Caller, answer, host, state, text, texts};

/// Files need real time, and the clock of these tests jumps when nobody works.
fn in_memory(agent: impl Agent + 'static) -> Caller {
    Caller::local(host(agent).state(Arc::new(MemoryStateStores::new())))
}

/// Gives these updates, with more time between them than between two artifacts.
struct Slowly(AgentInfo, Vec<AgentResponseUpdate>);

impl Agent for Slowly {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        let updates = self.1.clone();
        AgentStream::generate(move |out| async move {
            for update in updates.clone() {
                out.send(update).await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            AgentResponse::from_updates(updates)
        })
    }
}

fn replacing(id: &str, contents: Vec<Content>) -> AgentResponseUpdate {
    let mut update = agent_update(Some(id), contents);
    update.merge_mode = Some(MergeMode::Replace);
    update
}

/// The texts of each artifact event, and whether it is the last one.
fn artifacts(events: &[Value]) -> Vec<(Vec<&str>, bool)> {
    let updates = events.iter().filter_map(|event| {
        let update = event.get("artifactUpdate")?;
        assert_ne!(update["append"], true, "an artifact is always whole");
        let is_last = update["lastChunk"].as_bool().unwrap_or(false);
        Some((texts(&update["artifact"]), is_last))
    });
    updates.collect()
}

#[tokio::test]
async fn test_artifact_stream_marks_an_already_published_snapshot_as_the_last_chunk() {
    let agent = ActingAgent::new(Act::Stream(text_updates("m1", &["hello"])));
    let events = Caller::local(host(agent)).stream(text("hi")).await;
    let expected = [(vec!["hello"], false), (vec!["hello"], true)];
    assert_eq!(artifacts(&events), expected);
}

#[tokio::test(start_paused = true)]
async fn test_artifact_stream_preserves_replacements_and_message_boundaries() {
    let updates = vec![
        agent_update(Some("m1"), vec![Content::text("draft")]),
        replacing("m1", vec![Content::text("final")]),
        replacing("m2", vec![call("delete_file", "c1", "x")]),
    ];
    let agent = Slowly(AgentInfo::default(), updates);
    let events = in_memory(agent).stream(text("hi")).await;
    let expected = [
        (vec!["draft"], false),
        (vec!["final"], false),
        (vec!["final"], true),
    ];
    assert_eq!(artifacts(&events), expected);
}

#[tokio::test(start_paused = true)]
async fn test_empty_same_message_replacement_clears_the_persisted_artifact() {
    let updates = vec![
        agent_update(Some("m1"), vec![Content::text("draft")]),
        replacing("m1", Vec::new()),
    ];
    let caller = in_memory(Slowly(AgentInfo::default(), updates));
    let task = caller.send(text("hi")).await;
    let stored = caller.get(&task).await;
    assert_eq!(state(&stored), "TASK_STATE_COMPLETED");
    assert_eq!(stored["artifacts"].as_array().unwrap().len(), 1);
    assert_eq!(answer(&stored), [] as [&str; 0]);
}
