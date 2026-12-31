use std::sync::{Arc, Mutex};

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};
use agent_framework_hosting::{AgentState, RecentSessions};
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::ScriptedAgent;
use serde_json::json;

use crate::server::{hosting, id, saying, site_of, text, with_conversations};
use crate::site::Site;

fn ben(site: &Site) -> Site {
    Site {
        router: site.router.clone(),
        person: "ben",
    }
}

#[tokio::test]
async fn response_state_is_accessible_only_to_its_owner_async() {
    let ana = saying("The secret of Ana");
    let ben = ben(&ana);
    let id = id(&ana.respond(json!({"input": "Hi"})).await);
    let path = format!("/responses/{id}");

    let nothing = format!("Response '{id}' not found.");
    assert_eq!(ben.get(&path).await.error(404), nothing);
    assert_eq!(
        ben.get(&format!("{path}/input_items")).await.error(404),
        nothing
    );
    assert_eq!(ben.delete(&path).await.error(404), nothing);
    // The answer for a foreign id is the same as for an id that nobody has.
    let cancelled = ben.post(&format!("{path}/cancel"), &json!({})).await;
    assert_eq!(cancelled.error(404), nothing);
    let next = json!({"input": "Go on", "previous_response_id": id});
    let message = ben.post("/responses", &next).await.error(400);
    assert!(message.contains("not found"), "{message}");

    assert_eq!(text(&ana.get(&path).await.json()), "The secret of Ana");
    assert!(!id.contains("ana"));
}

#[tokio::test]
async fn streaming_response_state_is_accessible_only_to_its_owner_async() {
    let ana = saying("Ok");
    let events = ana.stream(json!({"input": "Hi"})).await;
    let path = format!("/responses/{}", id(&events[0]["response"]));
    ben(&ana).get(&path).await.error(404);
    assert_eq!(text(&ana.get(&path).await.json()), "Ok");
}

#[tokio::test]
async fn conversation_reference_is_scoped_for_responses_async() {
    let ana = with_conversations(ScriptedAgent::saying("Ok"));
    let ben = ben(&ana);
    let conversation = ana.new_conversation().await;
    ana.respond(json!({"input": "Of Ana", "conversation": conversation}))
        .await;

    for id in [conversation.clone(), format!("ana::{conversation}")] {
        let body = json!({"input": "Of Ben", "conversation": id});
        ben.post("/responses", &body).await.error(404);
    }

    let items = ana.items(&conversation).await;
    assert_eq!(
        items,
        [
            ("user".into(), "Of Ana".into()),
            ("assistant".into(), "Ok".into())
        ]
    );
}

#[tokio::test]
async fn background_response_uses_captured_conversation_storage_id_async() {
    let ana = with_conversations(ScriptedAgent::saying("Ok"));
    let conversation = ana.new_conversation().await;
    let body = json!({"input": "Later", "conversation": conversation, "background": true});
    let begun = ana.respond(body).await;
    ana.end_of(&id(&begun)).await;
    let items = ana.items(&conversation).await;
    assert_eq!(items[0], ("user".into(), "Later".into()));
}

#[tokio::test]
async fn background_response_with_session_store_preserves_caller_isolation_async() {
    let agent = ScriptedAgent::saying("Ok");
    let ana = hosting(agent.clone());
    let ben = ben(&ana);
    // Both callers name the same conversation.
    for site in [&ana, &ana, &ben] {
        let body = json!({"input": "Hi", "conversation": "conv_shared", "background": true});
        let begun = site.respond(body).await;
        site.end_of(&id(&begun)).await;
    }
    let requests = agent.requests();
    let ids: Vec<_> = requests
        .iter()
        .map(|run| run.session.as_ref().unwrap().id())
        .collect();
    assert_eq!(ids[0], ids[1]);
    assert_ne!(ids[0], ids[2]);
}

/// Writes down each key that a session was saved with.
#[derive(Default)]
struct Watched {
    inner: RecentSessions,
    saved: Mutex<Vec<SessionKey>>,
}

impl SessionStore for Watched {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        self.inner.load(key)
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        self.saved.lock().unwrap().push(key.clone());
        self.inner.save(key, session)
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        self.inner.delete(key)
    }
}

#[tokio::test]
async fn background_response_saves_session_with_agent_and_caller_partitions_async() {
    let store = Arc::new(Watched::default());
    let state = AgentState::new(ScriptedAgent::saying("Ok")).sessions(Arc::clone(&store) as _);
    let ana = site_of(&ResponsesServer::new(state));
    let begun = ana
        .respond(json!({"input": "Hi", "background": true}))
        .await;
    ana.end_of(&id(&begun)).await;

    let saved = store.saved.lock().unwrap();
    assert!(!saved.is_empty());
    for key in saved.iter() {
        let values: Vec<_> = key.owners().values().collect();
        assert_eq!(values, ["Test Agent", "ana"]);
    }
}

#[tokio::test]
async fn missing_isolation_key_fails_closed_async() {
    let agent = ScriptedAgent::saying("Ok");
    let nobody = Site {
        person: "",
        ..hosting(agent.clone())
    };
    let answer = nobody.post("/responses", &json!({"input": "Hi"})).await;
    answer.error(401);
    nobody.get("/responses/resp_1").await.error(401);
    assert!(agent.requests().is_empty());
}
