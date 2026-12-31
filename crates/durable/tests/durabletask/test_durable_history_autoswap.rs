//! Who keeps the conversation: the state, a store of the program, or the service of the model.

mod test_service_managed_sessions;

mod test_automatic_durable_history {
    use agent_framework_agent::SessionHistory;
    use agent_framework_core::History;
    use agent_framework_durable::HistoryMode;
    use agent_framework_testkit::{FakeClient, say};
    use serde_json::json;

    use crate::host::{Host, Plain, chat};
    use crate::service::{Store, builder, durable, kept, saved_session, storing};

    #[tokio::test]
    async fn test_agent_without_providers_gets_durable_history() {
        let mut host = Host::new(chat(&FakeClient::new([say("answer")])));
        host.say("question", "c0").await;
        assert_eq!(host.talk().len(), 2);
        assert_eq!(saved_session(&host)["state"], json!({}));
    }

    #[tokio::test]
    async fn test_in_memory_history_is_replaced_preserving_source_id() {
        let client = FakeClient::new(["one", "two"].map(say));
        let history = History::new(SessionHistory::with_id("custom_slot"));
        let agent = durable(builder(&client).provider(history));
        let mode = HistoryMode::Session("custom_slot".to_owned());
        let mut host = Host::new(agent.with_history(mode));
        host.say("a", "c0").await;
        host.say("b", "c1").await;
        assert_eq!(host.talk().len(), 4);
        assert_eq!(client.requests()[1].messages.visible().count(), 3);
        assert_eq!(saved_session(&host)["state"], json!({}));
    }

    #[tokio::test]
    async fn test_external_history_provider_is_left_alone() {
        let store = Store::new("external");
        let client = FakeClient::new([say("answer")]);
        let agent = builder(&client).provider(History::new(store.clone()));
        let mut host = Host::new(durable(agent));
        host.say("question", "c0").await;
        assert_eq!(store.texts(), ["question", "answer"]);
        assert_eq!(host.talk().len(), 0);
    }

    #[tokio::test]
    async fn test_store_false_overrides_a_service_storing_client() {
        for (stores, count) in [(None, 0), (Some(true), 0), (Some(false), 2)] {
            let answer = if stores == Some(false) {
                say("answer")
            } else {
                kept("answer", "S1")
            };
            let mut host = Host::new(chat(&storing(FakeClient::new([answer]))));
            let mut request = json!({"message": "question", "correlationId": "c0"});
            if let Some(stores) = stores {
                request["options"] = json!({"store": stores});
            }
            host.run(request).await;
            assert_eq!(host.talk().len(), count, "{stores:?}");
        }
    }

    #[tokio::test]
    async fn test_agent_without_context_pipeline_is_left_alone() {
        let agent = Plain::say("answer");
        let mut host = Host::new(agent.durable());
        host.say("a", "c0").await;
        host.say("b", "c1").await;
        assert_eq!(
            crate::history::texts(&agent.last_input()),
            ["a", "answer", "b"]
        );
    }
}

mod test_we_do_not_keep_a_second_copy_of_someone_elses_conversation {
    use agent_framework_core::History;
    use agent_framework_core::types::Message;
    use agent_framework_testkit::{FakeClient, say};
    use serde_json::{Value, json};

    use crate::history::texts;
    use crate::host::{Host, chat};
    use crate::service::{Store, builder, durable, taken};

    fn client() -> FakeClient {
        FakeClient::new((1..=4).map(|number| say(format!("reply-{number}"))))
    }

    async fn four_turns(mut host: Host) -> Host {
        for number in 0..4 {
            let text = format!("a reasonably long question number {number}");
            host.say(&text, &format!("c{number}")).await;
        }
        host
    }

    async fn external() -> (Host, Store) {
        let store = Store::new("external");
        let agent = builder(&client()).provider(History::new(store.clone()));
        (four_turns(Host::new(durable(agent))).await, store)
    }

    #[tokio::test]
    async fn test_requests_are_not_kept_twice() {
        let (host, store) = external().await;
        assert_eq!(store.texts().len(), 8);
        assert_eq!(host.state().message_count(), 0);
    }

    #[tokio::test]
    async fn test_responses_are_kept_in_the_mailbox_for_delivery() {
        let (mut host, _) = external().await;
        for number in 0..4 {
            let answer = host.say("again", &format!("c{number}")).await;
            assert_eq!(answer.text(), format!("reply-{}", number + 1));
        }
        assert_eq!(host.writes, 4);
    }

    #[tokio::test]
    async fn test_completion_is_recorded_separately_from_the_transcript() {
        let (host, _) = external().await;
        let raw = host.raw();
        assert_eq!(raw["data"]["conversationHistory"], json!([]));
        let receipts = raw["data"]["completionReceipts"].as_object().unwrap();
        assert_eq!(receipts.len(), 4);
        assert!(
            receipts
                .values()
                .all(|receipt| receipt["completedAt"].is_string())
        );
    }

    fn source(text: &str, id: &str) -> Value {
        let mut message = Message::user(text);
        message.message_id = Some(id.to_owned());
        json!(message)
    }

    #[tokio::test]
    async fn test_custom_context_ids_are_deduplicated_after_json_cold_reload() {
        let original = source("upstream original", "custom-source-id");
        let fresh = source("upstream new", "another-custom-id");
        for has_new in [false, true] {
            let store = Store::new("external");
            let client = client();
            let agent = || durable(builder(&client).provider(History::new(store.clone())));
            let mut host = Host::new(agent());
            let first = json!({
                "message": "upstream original",
                "correlationId": "first-delivery",
                "contextMessages": [original],
            });
            let answer = host.run(first.clone()).await;
            assert_eq!(host.state().message_count(), 0);
            assert_eq!(taken(&host), ["custom-source-id"]);

            host.agent = agent();
            let mut messages = vec![original.clone()];
            messages.extend(has_new.then(|| fresh.clone()));
            host.run(json!({
                "message": "logging-only input must not be replayed",
                "correlationId": "new-delivery",
                "contextMessages": messages,
            }))
            .await;
            let new: &[&str] = if has_new { &["upstream new"] } else { &[] };
            assert_eq!(client.calls(), 2);
            let sent = client.requests().pop().unwrap();
            let sent: Vec<_> = sent.messages.visible().cloned().collect();
            assert_eq!(
                texts(&sent),
                [&["upstream original", "reply-1"], new].concat()
            );
            let saved = [&["upstream original", "reply-1"], new, &["reply-2"]].concat();
            assert_eq!(store.texts(), saved);
            let names: &[&str] = if has_new {
                &["another-custom-id", "custom-source-id"]
            } else {
                &["custom-source-id"]
            };
            assert_eq!(taken(&host), names);
            assert_eq!(json!(host.run(first).await), json!(answer));
        }
    }

    #[tokio::test]
    async fn test_our_own_history_is_kept_in_full() {
        let host = four_turns(Host::new(chat(&client()))).await;
        let kinds = crate::history::kinds(&host.state());
        assert_eq!(kinds, ["request", "response"].repeat(4));
    }
}

mod test_rejected_conversation_id_recovery {
    use agent_framework_testkit::{FakeClient, Reply};

    use crate::host::{Host, chat};
    use crate::service::{coded, codes, kept, refuse, saved_session, storing};

    fn ok() -> Reply {
        kept("ok", "thread-1").into()
    }

    /// The conversation and the texts of each call.
    fn calls(client: &FakeClient) -> Vec<(Option<String>, Vec<String>)> {
        let calls = client.requests().into_iter().map(|request| {
            let messages: Vec<_> = request.messages.visible().cloned().collect();
            (
                request.options.conversation_id.clone(),
                crate::history::texts(&messages),
            )
        });
        calls.collect()
    }

    fn second() -> (Option<String>, Vec<String>) {
        (Some("thread-1".to_owned()), vec!["second".to_owned()])
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_late_id_is_recovered_without_resending_the_transcript() {
        let client = storing(FakeClient::new([ok(), refuse("not found"), ok()]));
        let mut host = Host::new(chat(&client));
        host.say("first", "c0").await;
        assert_eq!(host.say("second", "c1").await.text(), "ok");
        assert_eq!(calls(&client)[1..], [second(), second()]);
        assert_eq!(saved_session(&host)["service_session_id"], "thread-1");
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_id_that_never_resolves_fails_the_turn() {
        let refusals = std::iter::repeat_n((), 4).map(|()| refuse("not found"));
        let client = storing(FakeClient::new([ok()].into_iter().chain(refusals)));
        let mut host = Host::new(chat(&client));
        host.say("first", "c0").await;
        let answer = host.say("second", "c1").await;
        assert_eq!(calls(&client)[1..], vec![second(); 4]);
        assert_eq!(codes(&answer), ["ChatClient"]);
        assert_eq!(saved_session(&host)["service_session_id"], "thread-1");
    }

    #[tokio::test(start_paused = true)]
    async fn test_unrelated_bad_request_is_not_replayed() {
        let error = coded("too long", "context_length_exceeded");
        let client = storing(FakeClient::new([Reply::Broken(Vec::new(), error)]));
        let answer = Host::new(chat(&client)).say("first", "c0").await;
        assert_eq!(client.calls(), 1);
        assert_eq!(codes(&answer), ["ChatClient"]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_retries_are_bounded() {
        let refusals = std::iter::repeat_n((), 9).map(|()| refuse("not found"));
        let client = storing(FakeClient::new(refusals));
        let answer = Host::new(chat(&client)).say("first", "c0").await;
        assert_eq!(client.calls(), 4);
        assert_eq!(codes(&answer), ["ChatClient"]);
    }
}

mod test_follow_compaction_retention {
    use agent_framework_agent::SessionHistory;
    use agent_framework_core::types::Result;
    use agent_framework_core::{BoxFuture, ContextProvider, FinishedTurn, History, keys};
    use agent_framework_durable::{Retention, RetentionMode, StateBudget};
    use agent_framework_testkit::{FakeClient, say};
    use serde_json::{Value, json};

    use crate::host::Host;
    use crate::service::{builder, durable};

    /// Hides the first message from the model, as a compaction does.
    struct HideFirst;

    impl ContextProvider for HideFirst {
        fn id(&self) -> &'static str {
            "hide-first"
        }

        fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
            let changed = turn.session.update::<Value, _>(keys::HISTORY, |history| {
                history["messages"][0]["additional_properties"]["_excluded"] = json!(true);
            });
            Box::pin(std::future::ready(changed))
        }
    }

    /// How many messages the state has after two turns, and how many of them the model does not see.
    async fn two_turns(retention: Retention) -> (usize, usize) {
        let client = FakeClient::new(["one", "two"].map(say));
        let agent = builder(&client)
            .provider(HideFirst)
            .provider(History::new(SessionHistory::new()));
        let mut host = Host::new(durable(agent).with_retention(retention));
        host.say("a", "c0").await;
        host.say("b", "c1").await;
        let rows = crate::history::rows(&host.state());
        let hidden = rows
            .iter()
            .filter(|row| row["extensionData"]["_excluded"] == json!(true));
        (rows.len(), hidden.count())
    }

    #[tokio::test]
    async fn test_off_by_default() {
        assert_eq!(Retention::default().mode, RetentionMode::KeepAll);
        assert_eq!(Retention::default().budget, StateBudget::Off);
        assert_eq!(two_turns(Retention::default()).await, (4, 1));
    }

    #[tokio::test]
    async fn test_entity_forwards_the_flag() {
        let retention = Retention::new().with_mode(RetentionMode::FollowCompaction);
        // The turn that ends now stays as a whole. The next one removes what the model does not see.
        let (rows, hidden) = two_turns(retention).await;
        assert_eq!((rows, hidden), (3, 0));
    }

    #[tokio::test]
    async fn test_keep_all_does_not_prune_on_write() {
        for budget in [StateBudget::Off, StateBudget::Bytes(100_000)] {
            let retention = Retention::new().with_budget(budget);
            assert_eq!(two_turns(retention).await, (4, 1));
        }
    }
}
