//! `GroupChatWorkflowBuilderTests.cs`

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_core::{Agent as _, BoxFuture};
use agent_framework_orchestrations::{
    GroupChatBuilder, GroupChatDecision, GroupChatManager, GroupChatState, RoundRobinManager,
};
use agent_framework_testkit::ScriptedAgent;
use agent_framework_workflows::{
    BoxError, CheckpointStorage as _, Context, InMemoryCheckpointStorage, WorkflowCheckpoint,
    WorkflowResult,
};
use serde_json::Value;

use crate::common::{done, echo};
use crate::helpers::double_echo;

/// Who said what. The reader sees the answers of the participants as progress.
fn spoken(result: &WorkflowResult) -> Vec<String> {
    let answers = result.intermediate_outputs::<AgentResponse>().into_iter();
    answers.map(|answer| answer.text()).collect()
}

#[tokio::test]
async fn build_group_chat_agents_run_in_order_async() {
    for rounds in 1..=5 {
        let names = ["agent1", "agent2", "agent3"];
        let builder = GroupChatBuilder::new(names.map(double_echo)).manager(RoundRobinManager::new);
        let workflow = builder.max_rounds(rounds).intermediate_from_all().build();
        let result = done(workflow.unwrap().run("abc".to_owned())).await;

        // Each speaker gets what the others said since its last turn.
        let mut heard = [const { String::new() }; 3].map(|_| "abc".to_owned());
        let mut expected = Vec::new();
        for round in 0..rounds {
            let speaker = round % 3;
            let input = std::mem::take(&mut heard[speaker]);
            let text = format!("{}{input}{input}", names[speaker]);
            for (place, buffer) in heard.iter_mut().enumerate() {
                if place != speaker {
                    buffer.push_str(&text);
                }
            }
            expected.push(text);
        }
        assert_eq!(spoken(&result), expected);
    }
}

/// The default is 40 rounds, and one round is the smallest limit.
#[tokio::test]
async fn group_chat_manager_maximum_iteration_count_invalid_throws() {
    let rounds = async |change: fn(GroupChatBuilder) -> GroupChatBuilder| {
        let agent = echo("a1");
        let builder = GroupChatBuilder::new([&agent]).manager(RoundRobinManager::new);
        done(change(builder).build().unwrap().run("hi".to_owned())).await;
        agent.runs()
    };
    assert_eq!(rounds(|builder| builder).await, 40);
    assert_eq!(rounds(|builder| builder.max_rounds(0)).await, 1);
    assert_eq!(rounds(|builder| builder.max_rounds(1)).await, 1);
    // The usual limit of a workflow is 100 rounds of its own. It does not end a longer chat.
    assert_eq!(rounds(|builder| builder.max_rounds(60)).await, 60);
}

fn three() -> [Arc<ScriptedAgent>; 3] {
    ["agentA", "agentB", "agentC"].map(|name| ScriptedAgent::saying(name, name))
}

#[tokio::test]
async fn build_group_chat_broadcasts_delta_and_targets_turn_token_to_speaker_only_async() {
    let agents = three();
    let builder = GroupChatBuilder::new(&agents).manager(RoundRobinManager::new);
    done(
        builder
            .max_rounds(4)
            .build()
            .unwrap()
            .run("hello".to_owned()),
    )
    .await;
    let [a, b, c] = agents.map(|agent| agent.inputs());
    assert_eq!(a, [vec!["hello"], vec!["agentB", "agentC"]]);
    assert_eq!(b, [vec!["hello", "agentA"]]);
    assert_eq!(c, [vec!["hello", "agentA", "agentB"]]);
}

/// Takes turns, and changes what the participants hear.
struct Prefixing(RoundRobinManager);

impl GroupChatManager for Prefixing {
    fn next<'a>(
        &'a self,
        state: GroupChatState,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<GroupChatDecision, BoxError>> {
        assert!(
            !state
                .conversation
                .iter()
                .any(|one| one.text().starts_with('['))
        );
        self.0.next(state, ctx)
    }

    fn share(&self, messages: Vec<Message>) -> Vec<Message> {
        let change = |one: Message| {
            Message::new(
                one.role.clone(),
                vec![format!("[broadcast] {}", one.text()).into()],
            )
        };
        messages.into_iter().map(change).collect()
    }

    fn save(&self) -> Result<Value> {
        self.0.save()
    }

    fn restore(&self, state: Value) -> Result<()> {
        self.0.restore(state)
    }
}

#[tokio::test]
async fn build_group_chat_update_history_async_filters_broadcast_payload_async() {
    let [a, b, _] = three();
    let builder = GroupChatBuilder::new([&a, &b]);
    let builder = builder.manager(|| Prefixing(RoundRobinManager::new()));
    done(
        builder
            .max_rounds(2)
            .build()
            .unwrap()
            .run("hello".to_owned()),
    )
    .await;
    assert_eq!(a.inputs(), [["[broadcast] hello"]]);
    assert_eq!(b.inputs(), [["[broadcast] hello", "[broadcast] agentA"]]);
}

/// Goes on in the middle, from each checkpoint: the same speakers follow, and nobody hears itself.
#[tokio::test]
async fn build_group_chat_checkpoint_resume_mid_conversation_preserves_iteration_cursor_and_broadcast_exclusion_async()
 {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let agents = three();
    let builder = GroupChatBuilder::new(&agents)
        .manager(RoundRobinManager::new)
        .max_rounds(6)
        .intermediate_from_all();
    let run = builder.build().unwrap().run("hello".to_owned());
    let shared: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
    let all = spoken(&done(run.storage(shared)).await);
    assert_eq!(all, ["agentA", "agentB", "agentC"].repeat(2));

    let mut saved: Vec<WorkflowCheckpoint> = storage.list("GroupChat").await.unwrap();
    saved.sort_by(|one, two| one.timestamp.cmp(&two.timestamp));
    assert!(saved.len() >= 12);
    for (place, checkpoint) in saved.iter().enumerate() {
        let run = builder.build().unwrap().resume();
        let shared: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
        let run = run.checkpoint(&checkpoint.checkpoint_id).storage(shared);
        let rest = spoken(&done(run).await);
        // There is a checkpoint after each step of the orchestrator and of a speaker.
        assert_eq!(rest, all[place / 2..], "checkpoint {place}");
    }
    for agent in &agents {
        let own = agent.info().name.as_deref().unwrap();
        assert!(!agent.inputs().concat().iter().any(|text| text == own));
    }
}
