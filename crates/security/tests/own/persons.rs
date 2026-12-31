//! Approvals about the data of certain persons.

use agent_framework_core::types::{AgentResponse, Content};
use agent_framework_security::{
    Confidentiality, Label, LabelTracker, PolicyEnforcer, Principals, SecureAgent,
};
use agent_framework_testkit::{FakeClient, say};
use serde_json::json;

use super::{Talk, calls, tool};

fn only_for(user: &str) -> Label {
    let person = json!([{"tenant_id": "tenant-a", "user_id": user}]);
    let label = Label {
        confidentiality: Confidentiality::UserIdentity,
        ..Label::default()
    };
    label.only_for(&Principals::read(&person).unwrap())
}

fn question(answer: &AgentResponse) -> Content {
    answer.user_input_requests().next().unwrap().clone()
}

/// A person agreed to send the data of one person. The same reference with the data of another one is another question.
#[tokio::test]
async fn an_approval_is_only_for_the_persons_that_it_showed() {
    for is_changed in [false, true] {
        let policy = json!({"accepts_untrusted": true, "max_allowed_confidentiality": "public"});
        let (sink, seen) = tool("send", policy, "sent");
        let secure = SecureAgent::new(LabelTracker::new(), PolicyEnforcer::new().ask_person());
        let scope = |talk: &Talk| talk.secure.scope(&talk.session);
        let mut talk = Talk::with(FakeClient::default(), secure).tool(&sink);
        let id = scope(&talk)
            .variables()
            .store("data", &only_for("a"))
            .unwrap();
        let client = FakeClient::new([calls("send", json!({"value": format!("[{id}]")}))]);
        let client = client.then(say("done"));
        let agent = agent_framework_agent::ChatAgent::builder(client);
        let agent = agent.shared_provider(std::sync::Arc::clone(&talk.secure) as _);
        talk.agent = agent.tools(sink);
        let asked = question(&talk.say("Send it").await);
        if is_changed {
            let key = "secure_agent";
            let mut state: serde_json::Value = talk.session.get(key).unwrap().unwrap();
            let text = state["variables"].to_string();
            let changed = text.replace("\\\"a\\\"", "\\\"b\\\"");
            assert_ne!(text, changed);
            state["variables"] = serde_json::from_str(&changed).unwrap();
            talk.session.set(key, state);
        }
        let yes = asked.to_approval_response(true).unwrap();
        let answer = talk.say(yes).await;
        assert_eq!(seen.lock().unwrap().len(), usize::from(!is_changed));
        assert_eq!(
            answer.user_input_requests().count(),
            usize::from(is_changed)
        );
    }
}

/// A host records one new answer at a time after setting the conversation label.
#[test]
fn remembering_answers_scales_linearly_with_readers_and_answers() {
    use agent_framework_core::Session;
    use agent_framework_core::types::Message;
    use std::time::{Duration, Instant};

    fn sample(size: usize) -> Duration {
        let secure = SecureAgent::default();
        let session = Session::new();
        let people: Vec<_> = (0..size)
            .map(|i| only_for(&format!("reader-{i}")))
            .collect();
        let label = agent_framework_security::combine(&people);
        secure.scope(&session).set_context_label(&label).unwrap();
        let answers: Vec<_> = (0..size)
            .map(|i| Message::assistant(format!("answer {i}")))
            .collect();
        let start = Instant::now();
        for answer in &answers {
            secure
                .remember(&session, std::slice::from_ref(answer))
                .unwrap();
        }
        let elapsed = start.elapsed();
        assert_eq!(secure.scope(&session).context_label().unwrap(), label);
        elapsed
    }

    let fastest = |size| (0..5).map(|_| sample(size)).min().unwrap();
    let small = fastest(48);
    let large = fastest(192);
    assert!(
        large <= small * 8,
        "4x readers and answers took {large:?} versus {small:?}"
    );
}
