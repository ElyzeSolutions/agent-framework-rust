//! Requests over HTTP. The server is the router of this crate; in Python each program writes its own route.

use std::sync::{Arc, Mutex};

use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::{Act, ScriptedAgent};
use serde_json::{Value, json};

use crate::site::{Answer, Site};

/// The id of the session of each run, and which run it was in this session.
type Seen = Arc<Mutex<Vec<(String, u64)>>>;

fn site() -> (Site, Seen) {
    let seen = Seen::default();
    let log = Arc::clone(&seen);
    let agent = ScriptedAgent::new(Act::decide(move |request| {
        let session = request.session.as_ref().unwrap();
        let turn: u64 = session.get("runs").unwrap().unwrap();
        log.lock().unwrap().push((session.id().to_owned(), turn));
        Act::say(format!("turn {turn}"))
    }));
    let server = ResponsesServer::new(AgentState::new(agent));
    (Site::new(|rule, limits| server.router(rule, limits)), seen)
}

async fn post(site: &Site, body: Value) -> Answer {
    site.post("/responses", &body).await
}

fn turns(seen: &Seen) -> Vec<u64> {
    seen.lock().unwrap().iter().map(|(_, turn)| *turn).collect()
}

fn sessions(seen: &Seen) -> Vec<String> {
    let seen = seen.lock().unwrap();
    seen.iter().map(|(session, _)| session.clone()).collect()
}

mod test_non_streaming_round_trip {
    use super::*;

    #[tokio::test]
    async fn test_returns_responses_shaped_payload() {
        let answer = post(&site().0, json!({"input": "hello"})).await.json();

        assert_eq!(answer["object"], "response");
        assert_eq!(answer["status"], "completed");
        assert!(answer["id"].as_str().unwrap().starts_with("resp_"));
        let mut output = answer["output"].as_array().unwrap().iter();
        assert!(output.any(|item| item["type"] == "message"));
    }

    #[tokio::test]
    async fn test_invalid_input_returns_400_not_500() {
        let error = post(&site().0, json!({})).await.error(400);
        assert!(error.contains("input"), "{error}");
    }

    #[tokio::test]
    async fn test_conflicting_continuation_mechanisms_return_400() {
        let body =
            json!({"input": "hello", "previous_response_id": "resp_1", "conversation": "conv_1"});
        let error = post(&site().0, body).await.error(400);
        assert!(error.contains("mutually exclusive"), "{error}");
    }

    #[tokio::test]
    async fn test_missing_message_role_returns_400() {
        let body = json!({"input": [{"type": "message", "content": "hello"}]});
        let error = post(&site().0, body).await.error(400);
        assert!(error.contains("role"), "{error}");
    }
}

mod test_streaming_round_trip {
    use super::*;

    #[tokio::test]
    async fn test_stream_emits_created_delta_and_completed_events() {
        let body = json!({"input": "hello", "stream": true});
        let events = post(&site().0, body).await.events();

        assert_eq!(events[0]["type"], "response.created");
        let last = events.last().unwrap();
        assert_eq!(last["type"], "response.completed");
        let is_delta = |event: &Value| event["type"] == "response.output_text.delta";
        assert!(events.iter().any(is_delta));
        assert_eq!(last["response"]["status"], "completed");
        let id = last["response"]["id"].as_str().unwrap();
        assert!(id.starts_with("resp_"));
    }
}

mod test_session_continuity {
    use super::*;

    async fn after(site: &Site, id: Option<&Value>) -> Value {
        let mut body = json!({"input": "still there?"});
        if let Some(id) = id {
            body["previous_response_id"] = id.clone();
        }
        post(site, body).await.json()["id"].clone()
    }

    #[tokio::test]
    async fn test_previous_response_id_chain_preserves_session_across_three_turns() {
        let (site, seen) = site();

        let first = after(&site, None).await;
        let second = after(&site, Some(&first)).await;
        after(&site, Some(&second)).await;

        assert_eq!(turns(&seen), [1, 2, 3]);
        let sessions = sessions(&seen);
        assert!(sessions.iter().all(|session| *session == sessions[0]));
    }

    #[tokio::test]
    async fn test_previous_response_id_supports_independent_branches() {
        let (site, seen) = site();

        let root = after(&site, None).await;
        let (one, two) = tokio::join!(after(&site, Some(&root)), after(&site, Some(&root)));
        tokio::join!(after(&site, Some(&one)), after(&site, Some(&two)));

        assert_eq!(turns(&seen), [1, 2, 2, 3, 3]);
    }

    #[tokio::test]
    async fn test_conversation_preserves_session_across_turns() {
        let (site, seen) = site();

        for conversation in [json!("conv_stable"), json!({"id": "conv_stable"})] {
            post(&site, json!({"input": "hi", "conversation": conversation}))
                .await
                .json();
        }

        assert_eq!(turns(&seen), [1, 2]);
        let sessions = sessions(&seen);
        assert_eq!(sessions[0], sessions[1]);
    }

    #[tokio::test]
    async fn test_unrelated_requests_get_independent_sessions() {
        let (site, seen) = site();

        after(&site, None).await;
        after(&site, None).await;

        let sessions = sessions(&seen);
        assert_ne!(sessions[0], sessions[1]);
    }
}
