//! Port of `test_executors.py`.

mod test_client_agent_executor_run {
    use agent_framework_durable::DurableRunRequest;

    use crate::caller::{Counter, errors};

    #[tokio::test(start_paused = true)]
    async fn test_client_executor_run_returns_response() {
        let agent = Counter::default().agent("test_agent", 1);
        let request = DurableRunRequest::new("test message", "test-123").unwrap();
        let answer = agent.ask(&request, None).await.unwrap();
        assert_eq!(errors(&answer.response)[0].0, "response_timeout");
    }
}

mod test_client_agent_executor_polling_configuration {
    use std::time::Duration;

    use agent_framework_core::AgentExt;
    use agent_framework_durable::Polling;
    use tokio::time::Instant;

    use crate::caller::{Counter, errors};

    #[tokio::test(start_paused = true)]
    async fn test_executor_respects_custom_max_poll_retries() {
        let desk = Counter::default();
        let answer = desk.agent("test_agent", 2).run("Hello").await.unwrap();
        assert_eq!(desk.reads().len(), 2);
        let text = "Timeout waiting for agent response after 2 attempts";
        let expected = ("response_timeout".to_owned(), text.to_owned());
        assert_eq!(errors(&answer), [expected]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_executor_respects_custom_poll_interval() {
        let desk = Counter::default();
        let start = Instant::now();
        desk.agent("test_agent", 3).run("Hello").await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_millis(750));
        assert_eq!(desk.reads().len(), 3);
        // The pause doubles up to its limit, and the last one ends with the time limit.
        let desk = Counter::default();
        let polling = Polling::within(Duration::from_secs(10));
        let agent = desk.client().with_polling(polling).agent("test_agent");
        let start = Instant::now();
        agent.unwrap().run("Hello").await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(10));
        // 0.05, 0.1, 0.2, 0.4, 0.8, 1.6, 3, 3 and the rest of 0.85 seconds.
        assert_eq!(desk.reads().len(), 9);
    }
}

mod test_client_agent_executor_fire_and_forget {
    use agent_framework_core::types::Role;
    use agent_framework_core::{AgentExt, ChatOptions};
    use agent_framework_durable::DurableRunRequest;
    use serde_json::json;
    use tokio::time::Instant;

    use crate::caller::Counter;

    #[tokio::test(start_paused = true)]
    async fn test_fire_and_forget_returns_immediately() {
        let desk = Counter::default();
        let mut options = ChatOptions::default();
        options
            .extra
            .insert("wait_for_response".to_owned(), json!(false));
        let start = Instant::now();
        let agent = desk.agent("test_agent", 10);
        agent.run("test message").options(options).await.unwrap();
        assert!(start.elapsed().is_zero());
        assert_eq!((desk.signals().len(), desk.reads().len()), (1, 0));
        let request = desk.request();
        assert!(!request.wait_for_response);
        assert_eq!(json!(request.options), json!({}));
    }

    #[tokio::test(start_paused = true)]
    async fn test_fire_and_forget_returns_empty_response() {
        let mut request = DurableRunRequest::new("test message", "test-456").unwrap();
        request.wait_for_response = false;
        let agent = Counter::default().agent("test_agent", 1);
        let answer = agent.ask(&request, None).await.unwrap().response;
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.messages[0].role, Role::SYSTEM);
        let text = answer.messages[0].text();
        for part in ["accepted", "test-456", "background"] {
            assert!(text.contains(part), "{part} is not in {text}");
        }
        let expected = json!({"durable_status": "accepted", "correlation_id": "test-456"});
        assert_eq!(json!(answer.additional_properties), expected);
    }
}

/// An orchestration that asks the agent one time.
pub mod one_call {
    use agent_framework_core::types::{AgentResponse, Error};
    use agent_framework_core::{JsonSchemaFormat, ResponseFormat};
    use agent_framework_durable::{
        AgentSessionId, DurableRunRequest, DurableSession, OrchestratedAgent,
    };
    use serde_json::{Value, json};

    use crate::stage::{Played, play};

    pub fn request(waits: bool) -> DurableRunRequest {
        let mut request = DurableRunRequest::new("test", "test-789").unwrap();
        request.wait_for_response = waits;
        request
    }

    pub async fn ask(request: DurableRunRequest, answer: Result<Value, Error>) -> Played {
        play(answer, move |context| {
            let agent = OrchestratedAgent::new("test_agent")?;
            let address = AgentSessionId::new("test_agent", "specific-key-123");
            let answer = agent.ask(context, &request, &DurableSession::at(&address))?;
            Ok(json!({"response": answer.response, "value": answer.value}))
        })
        .await
    }

    pub fn response(played: &Played) -> AgentResponse {
        serde_json::from_value(played.output()["response"].clone()).unwrap()
    }

    /// The model must give an object with these names.
    pub fn typed() -> DurableRunRequest {
        let mut request = request(true);
        request.response_format = Some(ResponseFormat::JsonSchema(JsonSchemaFormat {
            name: "Answer".to_owned(),
            schema: json!({"type": "object"}).into(),
            strict: true,
            description: None,
        }));
        request
    }
}

mod test_orchestration_agent_executor_fire_and_forget {
    use agent_framework_core::types::Role;
    use serde_json::json;

    use super::one_call::{ask, request, response};
    use crate::caller::plain_answer;

    #[tokio::test]
    async fn test_orchestration_fire_and_forget_calls_signal_entity() {
        let played = ask(request(false), Ok(json!(null))).await;
        assert_eq!(played.calls.len(), 1);
        assert!(played.calls[0].is_signal);
    }

    #[tokio::test]
    async fn test_orchestration_fire_and_forget_returns_acceptance_response() {
        let answer = response(&ask(request(false), Ok(json!(null))).await);
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.messages[0].role, Role::SYSTEM);
        assert!(answer.messages[0].text().contains("test-789"));
        assert_eq!(answer.additional_properties["durable_status"], "accepted");
    }

    #[tokio::test]
    async fn test_orchestration_blocking_mode_calls_call_entity() {
        let played = ask(request(true), Ok(plain_answer(&["Hello!"]))).await;
        assert_eq!(played.calls.len(), 1);
        assert!(!played.calls[0].is_signal);
    }
}

mod test_orchestration_agent_executor_run {
    use agent_framework_core::types::Message;
    use agent_framework_durable::{
        AgentSessionId, DurableRunRequest, DurableSession, OrchestratedAgent,
    };
    use serde_json::json;

    use super::one_call::{ask, request};
    use crate::caller::plain_answer;
    use crate::stage::play_calls;

    #[tokio::test]
    async fn test_orchestration_executor_calls_entity_with_correct_parameters() {
        let played = ask(request(true), Ok(plain_answer(&["Hello!"]))).await;
        let call = &played.calls[0];
        assert_eq!(call.entity.name(), "dafx-test_agent");
        assert_eq!(call.operation, "run");
        assert_eq!(call.input, Some(request(true).to_json().unwrap()));
    }

    #[tokio::test]
    async fn test_orchestration_executor_uses_session_durable_id() {
        let played = ask(request(true), Ok(plain_answer(&["Hello!"]))).await;
        assert_eq!(played.calls[0].entity.key(), "specific-key-123");
        // The session of another agent is an error, and nobody is called.
        let played = play_calls(0, Ok(json!(null)), |context| {
            let agent = OrchestratedAgent::new("test_agent")?;
            let session = DurableSession::at(&AgentSessionId::new("other", "k"));
            agent.run(context, &[Message::user("Hello")], &session)?;
            Ok(json!(null))
        });
        assert!(
            played
                .await
                .failure()
                .contains("belongs to the agent 'other'")
        );
    }

    #[tokio::test]
    async fn test_orchestration_executor_run_returns_durable_agent_task() {
        let played = play_calls(2, Ok(plain_answer(&["Hello!"])), |context| {
            let agent = OrchestratedAgent::new("test_agent")?;
            let session = agent.create_session(context)?;
            agent.run(context, &[Message::user("one")], &session)?;
            let answer = agent.run(context, &[Message::user("two")], &session)?;
            Ok(json!(answer.text()))
        });
        let played = played.await;
        assert_eq!(played.output(), "Hello!");
        let requests = played.calls.iter().map(|call| {
            let request = DurableRunRequest::from_json(call.input.clone().unwrap()).unwrap();
            assert_eq!(request.orchestration_id.as_deref(), Some("instance"));
            assert!(request.created_at.is_some());
            (request.message, request.correlation_id)
        });
        let requests: Vec<_> = requests.collect();
        assert_eq!(
            (requests[0].0.as_str(), requests[1].0.as_str()),
            ("one", "two")
        );
        // The code ran again from its start, and each request kept its own id.
        assert_ne!(requests[0].1, requests[1].1);
        assert_eq!(played.calls[0].entity, played.calls[1].entity);
    }
}

mod test_durable_agent_task {
    use agent_framework_core::types::{Error, ErrorKind, Role};
    use serde_json::json;

    use super::one_call::{ask, request, response, typed};
    use crate::caller::plain_answer;

    #[tokio::test]
    async fn test_durable_agent_task_transforms_successful_result() {
        let answer = response(&ask(request(true), Ok(plain_answer(&["Hello!"]))).await);
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.messages[0].role, Role::ASSISTANT);
        assert_eq!(answer.text(), "Hello!");
    }

    #[tokio::test]
    async fn test_durable_agent_task_propagates_failure() {
        let error = Error::new(ErrorKind::Other, "Entity error");
        let played = ask(request(true), Err(error)).await;
        assert!(
            played.failure().contains("Entity error"),
            "{}",
            played.failure()
        );
    }

    #[tokio::test]
    async fn test_durable_agent_task_validates_response_format() {
        let played = ask(typed(), Ok(plain_answer(&[r#"{"answer": "42"}"#]))).await;
        assert_eq!(played.output()["value"], json!({"answer": "42"}));
    }

    #[tokio::test]
    async fn test_durable_agent_task_fails_on_malformed_response() {
        let played = ask(request(true), Ok(json!("invalid string response"))).await;
        assert!(played.failure().contains("not an answer"));
        assert!(!played.failure().contains("invalid string response"));
    }

    #[tokio::test]
    async fn test_durable_agent_task_fails_on_invalid_response_format() {
        let played = ask(typed(), Ok(plain_answer(&["no JSON"]))).await;
        assert!(played.failure().contains("another form"));
        assert!(!played.failure().contains("no JSON"));
    }

    #[tokio::test]
    async fn test_durable_agent_task_handles_empty_response() {
        let answer = response(&ask(request(true), Ok(plain_answer(&[]))).await);
        assert_eq!(answer.messages.len(), 0);
    }

    #[tokio::test]
    async fn test_durable_agent_task_handles_multiple_messages() {
        let answer = plain_answer(&["First message", "Second message"]);
        let answer = response(&ask(request(true), Ok(answer)).await);
        let roles: Vec<_> = answer
            .messages
            .iter()
            .map(|message| message.role.as_str())
            .collect();
        assert_eq!(roles, ["assistant", "assistant"]);
    }

    #[tokio::test]
    async fn test_durable_agent_task_completes_with_complex_response_format() {
        let text = r#"{"name": "test", "count": 42, "items": ["a", "b", "c"]}"#;
        let played = ask(typed(), Ok(plain_answer(&[text]))).await;
        let expected = json!({"name": "test", "count": 42, "items": ["a", "b", "c"]});
        assert_eq!(played.output()["value"], expected);
    }
}
