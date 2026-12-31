//! `test_checkpoint_types.py`

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_orchestrations::{
    AgentRequestInfoResponse, GroupChatBuilder, GroupChatParticipantMessage,
    GroupChatRequestMessage, GroupChatResponseMessage, HandoffAgentUserRequest,
    MagenticPlanReviewRequest, MagenticPlanReviewResponse, MagenticProgressLedger,
    MagenticProgressLedgerItem, MagenticResetSignal,
};
use agent_framework_workflows::{
    BoxError, CheckpointStorage, Context, DataValue, Executor, WorkflowCheckpoint, WorkflowData,
};
use serde_json::json;

use crate::common::streamed;
use crate::helpers::{TempFolder, checkpoints};

fn item<T>(reason: &str, answer: T) -> MagenticProgressLedgerItem<T> {
    MagenticProgressLedgerItem {
        reason: reason.to_owned(),
        answer,
    }
}

fn ledger() -> MagenticProgressLedger {
    MagenticProgressLedger {
        is_request_satisfied: item("not yet", false),
        is_in_loop: item("no repeats", false),
        is_progress_being_made: item("advancing", true),
        next_speaker: item("their turn", "researcher".to_owned()),
        instruction_or_question: item("needs detail", "Find the source.".to_owned()),
    }
}

fn review() -> MagenticPlanReviewRequest {
    MagenticPlanReviewRequest {
        plan: Message::assistant("the plan"),
        current_progress: Some(ledger()),
        is_stalled: true,
    }
}

/// Saves the value in a file and loads it.
async fn reloaded(storage: &dyn CheckpointStorage, value: DataValue) -> DataValue {
    let mut checkpoint = WorkflowCheckpoint::new("orchestration", "test-hash");
    let saved = serde_json::to_value(value).unwrap();
    checkpoint.state.insert("payload".to_owned(), saved);
    let id = checkpoint.checkpoint_id.clone();
    storage.save(&checkpoint).await.unwrap();
    let mut loaded = storage.load(&id).await.unwrap();
    let saved = loaded.state.remove("payload").unwrap();
    serde_json::from_value(saved).unwrap()
}

async fn check<T: WorkflowData + PartialEq + std::fmt::Debug>(value: T) {
    let folder = TempFolder::new();
    let back = reloaded(&*folder.storage(), value.clone().into_value()).await;
    assert!(back.is::<T>());
    assert_eq!(back.get::<T>().unwrap(), value);
}

#[tokio::test]
async fn test_orchestration_type_survives_checkpoint_round_trip() {
    let message = Message::assistant("hello");
    let messages = vec![message.clone()];
    check(GroupChatRequestMessage {
        additional_instruction: Some("go".to_owned()),
        metadata: json!({"round": 1}).as_object().cloned(),
    })
    .await;
    check(GroupChatParticipantMessage {
        messages: messages.clone(),
    })
    .await;
    check(GroupChatResponseMessage { message }).await;
    check(MagenticResetSignal {}).await;
    let agent_response = AgentResponse::new(messages.clone());
    check(HandoffAgentUserRequest { agent_response }).await;
    check(AgentRequestInfoResponse {
        messages: messages.clone(),
    })
    .await;
    check(MagenticPlanReviewResponse { review: messages }).await;
    check(review()).await;
}

#[tokio::test]
async fn test_plan_review_request_restores_its_nested_progress_ledger() {
    let folder = TempFolder::new();
    let back = reloaded(&*folder.storage(), review().into_value()).await;
    let request: MagenticPlanReviewRequest = back.get().unwrap();
    assert!(request.is_stalled);
    let progress = request.current_progress.unwrap();
    assert_eq!(progress.next_speaker.answer, "researcher");
    assert!(!progress.is_request_satisfied.answer);
    assert_eq!(progress.instruction_or_question.reason, "needs detail");
}

#[tokio::test]
async fn test_group_chat_with_a_custom_executor_participant_keeps_every_checkpoint_readable() {
    let custom = Executor::builder("custom")
        .on(
            |_: GroupChatRequestMessage, ctx: Context<GroupChatResponseMessage>| async move {
                let message = Message::assistant("custom reply");
                ctx.send(GroupChatResponseMessage { message });
                Ok(())
            },
        )
        .on(|_: GroupChatParticipantMessage, _: Context| std::future::ready(Ok(())))
        .build()
        .unwrap();
    let folder = TempFolder::new();
    let storage = folder.storage();
    let builder = GroupChatBuilder::new([custom]).max_rounds(2);
    let builder = builder.select(|_| async { Ok::<_, BoxError>("custom".to_owned()) });
    let workflow = builder.checkpoints(folder.storage()).build().unwrap();
    streamed(workflow.run("test task".to_owned())).await;
    let files = folder.files();
    assert_ne!(files.len(), 0);
    let mut listed = checkpoints(&*storage, workflow.name()).await;
    listed.sort();
    assert_eq!(listed, files);
    for id in files {
        storage.load(&id).await.unwrap();
    }
}
