use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_durable::durabletask::wire::operation_result::ResultType;
use agent_framework_durable::durabletask::wire::{
    EntityBatchRequest, EntityBatchResult, OperationRequest,
};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::host::{Host, answer, call};

const ENTITY: &str = "@dafx-writer@conv-1";

/// One conversation of an agent with a memory.
struct Talk {
    host: Host,
    state: Option<String>,
}

impl Talk {
    fn new(answers: &[&str]) -> Self {
        let client = FakeClient::new(answers.iter().map(|text| say(*text)));
        let agent = ChatAgent::builder(client).name("writer").build().unwrap();
        Self {
            host: Host::of(Arc::new(agent)),
            state: None,
        }
    }

    async fn operate(&mut self, operation: &str, input: Option<Value>) -> Value {
        let batch = EntityBatchRequest {
            instance_id: ENTITY.to_owned(),
            entity_state: self.state.take(),
            operations: vec![OperationRequest {
                operation: operation.to_owned(),
                request_id: "1".to_owned(),
                input: input.map(|input| input.to_string()),
                ..OperationRequest::default()
            }],
            ..EntityBatchRequest::default()
        };
        let (status, body) = self.host.app.invoke("dafx-writer", &call(&batch)).await;
        assert_eq!(status, 200);
        let result: EntityBatchResult = answer(&body);
        self.state = result.entity_state;
        match result.results[0].result_type.clone() {
            Some(ResultType::Success(done)) => done
                .result
                .map_or(Value::Null, |text| serde_json::from_str(&text).unwrap()),
            other => panic!("the operation failed: {other:?}"),
        }
    }

    async fn say(&mut self, text: &str, turn: &str) -> Value {
        let input = json!({"message": text, "correlationId": turn});
        self.operate("run", Some(input)).await
    }

    /// The saved requests and answers.
    fn history(&self) -> Vec<Value> {
        let Some(state) = &self.state else {
            return Vec::new();
        };
        let state: Value = serde_json::from_str(state).unwrap();
        let history = state["data"]["conversationHistory"].as_array();
        history.cloned().unwrap_or_default()
    }
}

#[tokio::test]
async fn test_entity_run_agent_operation() {
    let mut talk = Talk::new(&["Test response"]);

    let answer = talk.say("Test message", "corr-app-entity-1").await;

    assert_eq!(
        answer["messages"][0]["contents"][0]["text"],
        "Test response"
    );
    assert_eq!(talk.history().len(), 2);
}

#[tokio::test]
async fn test_entity_stores_conversation_history() {
    let mut talk = Talk::new(&["Response 1", "Response 1"]);

    talk.say("Message 1", "corr-app-entity-2").await;
    talk.say("Message 2", "corr-app-entity-2b").await;

    let history = talk.history();
    let messages = |entry: usize| history[entry]["messages"].as_array().unwrap();
    assert_eq!((messages(0).len(), messages(2).len()), (1, 1));
    assert_eq!(messages(0)[0]["role"], "user");
    assert_eq!(messages(0)[0]["contents"][0]["text"], "Message 1");
    assert_eq!(messages(1)[0]["role"], "assistant");
    assert_eq!(messages(1)[0]["contents"][0]["text"], "Response 1");
}

#[tokio::test]
async fn test_entity_increments_message_count() {
    let mut talk = Talk::new(&["Response", "Response"]);
    assert_eq!(talk.history().len(), 0);

    talk.say("Message 1", "corr-app-entity-3a").await;
    assert_eq!(talk.history().len(), 2);

    talk.say("Message 2", "corr-app-entity-3b").await;
    assert_eq!(talk.history().len(), 4);
}

#[tokio::test]
async fn test_entity_reset() {
    let mut talk = Talk::new(&["Response"]);
    talk.say("Message 1", "corr-app-entity-4").await;

    talk.operate("reset", None).await;

    assert_eq!(talk.history().len(), 0);
}
