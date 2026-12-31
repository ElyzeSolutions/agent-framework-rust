//! An agent that shows its model only the newest part of a long conversation. The conversation itself stays complete.

mod test_conversation_compaction {
    use std::sync::Arc;

    use agent_framework_agent::{ChatAgent, SessionHistory};
    use agent_framework_compaction::{CompactionProvider, SlidingWindowStrategy};
    use agent_framework_core::types::{AgentResponse, Message};
    use agent_framework_core::{ChatRequest, History};
    use agent_framework_durable::{DurableAgent, DurableSession, RemoteAgent, SessionState};
    use agent_framework_testkit::{FakeClient, Reply, say};
    use serde_json::{Value, json};

    use crate::history::texts;
    use crate::town::{Town, ask};

    const KEPT_GROUPS: usize = 4;

    /// The answer has all that the model got.
    fn open() -> Town {
        let retell = |request: &ChatRequest| {
            let messages: Vec<Message> = request.messages.visible().cloned().collect();
            let mut answer = say(format!("<{}>", texts(&messages).join(",")));
            answer.created_at = Some("2026-09-17T08:00:00Z".to_owned());
            answer
        };
        let model = FakeClient::new(std::iter::repeat_n(Reply::decide(retell), 10));
        let window = SlidingWindowStrategy::new(KEPT_GROUPS).unwrap();
        let compaction = CompactionProvider::new().with_after(Arc::new(window));
        let agent = ChatAgent::builder(model)
            .name("Historian")
            .provider(compaction)
            .provider(History::new(SessionHistory::new().skip_excluded()))
            .build();
        let agent = DurableAgent::new(Arc::new(agent.unwrap())).unwrap();
        Town::open(|tasks| agent.register(tasks).unwrap())
    }

    /// Turns with the texts `1`, `2` and so on.
    async fn talk(town: &Town, turns: usize) -> (RemoteAgent, DurableSession, Vec<AgentResponse>) {
        let agent = town.agent("Historian");
        let session = agent.create_session();
        let mut answers = Vec::new();
        for number in 1..=turns {
            answers.push(ask(&agent, &session, &number.to_string()).await);
        }
        (agent, session, answers)
    }

    /// The saved messages, from the oldest to the newest one.
    fn saved(raw: &Value) -> Vec<Value> {
        let entries = raw["data"]["conversationHistory"].as_array().unwrap();
        let messages = entries.iter().map(|entry| entry["messages"].as_array());
        messages.flat_map(Option::unwrap).cloned().collect()
    }

    #[tokio::test]
    async fn test_agent_registration() {
        assert_eq!(open().agent("Historian").name(), "Historian");
    }

    #[tokio::test]
    async fn test_session_is_persisted_and_scoped() {
        let town = open();
        let (_, session, _) = talk(&town, 2).await;
        let stored = town.raw(&session).await["data"]["session"].clone();
        let key = session.address().unwrap().unwrap().key;
        let id = stored["session_id"].as_str().unwrap();
        assert!(id.ends_with(&format!("@{key}")), "{id}");
        assert!(id.to_lowercase().contains("dafx-historian"), "{id}");
        // The conversation is there once, and not a second time in the session.
        assert!(stored["state"].get("in_memory").is_none(), "{stored}");
    }

    #[tokio::test]
    async fn test_persisted_state_matches_the_shared_schema() {
        let schema = include_str!("../data/durable-agent-entity-state.json");
        let schema: Value = serde_json::from_str(schema).unwrap();
        let schema = jsonschema::draft202012::new(&schema).unwrap();
        let town = open();
        let (_, session, _) = talk(&town, KEPT_GROUPS + 1).await;
        let raw = town.raw(&session).await;
        let problems: Vec<_> = schema
            .iter_errors(&raw)
            .map(|one| one.to_string())
            .collect();
        assert_eq!(problems, Vec::<String>::new());
        let mut wrong = raw.clone();
        wrong["data"]["conversationHistory"][0]["messages"] = json!("no list");
        assert!(!schema.is_valid(&wrong));
        assert!(saved(&raw).iter().any(|one| one["messageId"].is_string()));
    }

    #[tokio::test]
    async fn test_recent_context_survives_compaction() {
        let town = open();
        let (agent, session, _) = talk(&town, 3).await;
        ask(&agent, &session, "BLUEHERON").await;
        let answer = ask(&agent, &session, "What?").await.text();
        assert!(answer.contains("BLUEHERON"), "{answer}");
        assert!(!answer.starts_with("<1,"), "{answer}");
    }

    #[tokio::test]
    async fn test_compaction_annotations_are_persisted() {
        let town = open();
        let (_, session, _) = talk(&town, KEPT_GROUPS + 3).await;
        let saved = saved(&town.raw(&session).await);
        let is_hidden = |one: &Value| one["extensionData"]["_excluded"] == true;
        let hidden = saved.iter().filter(|one| is_hidden(one)).count();
        assert!(hidden >= saved.len() - KEPT_GROUPS - 2, "{hidden}");
        assert!(!is_hidden(saved.last().unwrap()));
        let mut names: Vec<_> = saved.iter().map(|one| one["messageId"].as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), saved.len());
        assert!(names[0].is_some());
    }

    #[tokio::test]
    async fn test_local_provider_retains_selected_inputs_and_outputs_with_keep_all() {
        let town = open();
        let turns = KEPT_GROUPS + 3;
        let (_, session, answers) = talk(&town, turns).await;
        let raw = town.raw(&session).await;
        let entries = raw["data"]["conversationHistory"].as_array().unwrap();
        let of = |kind: &str| -> Vec<Value> {
            let same = entries.iter().filter(|entry| entry["$type"] == kind);
            let messages = same.flat_map(|entry| entry["messages"].as_array().unwrap());
            messages
                .map(|one| one["contents"][0]["text"].clone())
                .collect()
        };
        let prompts: Vec<_> = (1..=turns)
            .map(|number| json!(number.to_string()))
            .collect();
        assert_eq!(of("request"), prompts);
        let answers: Vec<_> = answers.iter().map(|answer| json!(answer.text())).collect();
        assert_eq!(of("response"), answers);
        let receipts = raw["data"]["completionReceipts"].as_object().unwrap();
        assert_eq!(receipts.len(), turns);
        assert!(raw["data"].get("truncation").is_none());
    }

    #[tokio::test]
    async fn test_mailbox_delivers_original_response_without_transcript_entries() {
        let town = open();
        let (_, session, answers) = talk(&town, 1).await;
        let mut raw = town.raw(&session).await;
        let results = raw["data"]["terminalResults"].as_object().unwrap().clone();
        let [(turn, result)] = results.iter().collect::<Vec<_>>()[..] else {
            panic!("one result: {results:?}");
        };
        assert_eq!(result["response"]["createdAt"], "2026-09-17T08:00:00Z");
        let receipt = &raw["data"]["completionReceipts"][turn];
        for (part, state) in [(result, None), (receipt, Some("available"))] {
            assert_eq!(part["correlationId"], *turn);
            assert_eq!(part["outcome"], "succeeded");
            assert_eq!(part["completedAt"], result["completedAt"]);
            assert_eq!(part["resultExpiresAt"], result["resultExpiresAt"]);
            assert_eq!(part.get("resultState").and_then(Value::as_str), state);
        }
        // The answer does not come from the conversation.
        raw["data"]["conversationHistory"] = json!([]);
        let state: SessionState = crate::state::read(&raw);
        assert_eq!(state.entries().count(), 0);
        let answer = crate::town::answer_of(&state, turn);
        assert_eq!(json!(answer), json!(answers[0]));
    }
}
