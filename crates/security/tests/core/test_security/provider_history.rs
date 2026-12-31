//! Histories, other providers and compaction around the provider.

mod test_secure_agent_session_isolation {
    use std::sync::{Arc, Mutex};

    use agent_framework_compaction::{
        CompactionProvider, SummarizationStrategy, ToolResultCompactionStrategy,
    };
    use agent_framework_core::transcript::MessageList;
    use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result, Role};
    use agent_framework_core::{
        BoxFuture, CompactionStrategy, ContextProvider, History, HistoryStore, Session, Turn,
    };
    use agent_framework_security::{
        Confidentiality, Integrity, Label, LabelTracker, PolicyEnforcer, SecureAgent,
    };
    use agent_framework_testkit::{FakeClient, reloaded, say};
    use serde_json::json;

    use super::super::secured::{Talk, calls, protected};
    use super::super::untrusted;

    const PRIVATE: &str = "private";

    fn strict() -> Label {
        untrusted(Confidentiality::Private)
    }

    /// A store of somebody else. It can fail one time, and another writer can add messages.
    #[derive(Clone, Default)]
    struct Store {
        id: &'static str,
        messages: Arc<Mutex<Vec<Message>>>,
        fails: Arc<Mutex<bool>>,
        /// It keeps nothing of the runs.
        is_fixed: bool,
    }

    impl Store {
        fn new(id: &'static str, messages: Vec<Message>) -> Self {
            Self {
                id,
                messages: Arc::new(Mutex::new(messages)),
                ..Self::default()
            }
        }

        fn fixed(id: &'static str, text: &str) -> Self {
            Self {
                is_fixed: true,
                ..Self::new(id, vec![Message::assistant(text)])
            }
        }

        fn change(&self, change: impl FnOnce(&mut Vec<Message>)) {
            change(&mut self.messages.lock().unwrap());
        }
    }

    impl HistoryStore for Store {
        fn id(&self) -> &str {
            self.id
        }

        fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
            let fails = std::mem::take(&mut *self.fails.lock().unwrap());
            let loaded = if fails {
                Err(Error::new(ErrorKind::Storage, "history load failed"))
            } else {
                Ok(self.messages.lock().unwrap().clone())
            };
            Box::pin(std::future::ready(loaded))
        }

        fn save<'a>(&'a self, _: &'a Session, new: &'a [Message]) -> BoxFuture<'a, Result<()>> {
            if !self.is_fixed {
                self.change(|messages| messages.extend_from_slice(new));
            }
            Box::pin(std::future::ready(Ok(())))
        }
    }

    /// A provider that adds messages.
    struct Notes(&'static str, Vec<Message>);

    impl ContextProvider for Notes {
        fn id(&self) -> &str {
            self.0
        }

        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            turn.add_messages(self.0, self.1.clone());
            Box::pin(std::future::ready(Ok(())))
        }
    }

    type Calls = Arc<Mutex<Vec<(String, String)>>>;

    /// A provider that asks the program for the labels, and what the program was asked.
    fn labeled(
        label: impl Fn(&str, &Message) -> Label + Send + Sync + 'static,
    ) -> (SecureAgent, Calls) {
        let calls = Calls::default();
        let seen = Arc::clone(&calls);
        let secure = SecureAgent::default().message_labeler(move |source, message| {
            let kind = message.contents[0].type_name().to_owned();
            seen.lock().unwrap().push((source.to_owned(), kind));
            label(source, message)
        });
        (secure, calls)
    }

    #[tokio::test]
    async fn test_history_loaded_after_security_is_folded_before_tool_execution() {
        let (tool, seen) = protected(PRIVATE);
        let store = Store::fixed("later-history", "Unstamped history loaded later");
        let talk = Talk::new(calls("protected_action")).tool(&tool);
        let talk = talk.then(History::new(store));
        talk.say("Continue").await;
        assert_eq!(seen.lock().unwrap().len(), 0);
        assert_eq!(talk.label(), strict());
    }

    #[tokio::test]
    async fn test_non_history_context_provider_messages_remain_deferred() {
        let notes = Notes("memory", vec![Message::assistant("Trusted plugin context")]);
        let talk = Talk::new(FakeClient::default()).then(notes);
        talk.say("Hi").await;
        assert_eq!(talk.label(), Label::default());
    }

    #[tokio::test]
    async fn test_message_labeler_uses_authoritative_source_and_reuses_label_for_replay() {
        let text = "Application-owned provider context";
        let claim = json!({"integrity": "untrusted", "confidentiality": "private"});
        let message = Message::assistant(text)
            .with_property("_attribution", json!({"source_id": "forged-source"}))
            .with_property("security_label", claim.clone());
        let store = Store::new("trusted-memory", vec![message]);
        let (secure, asked) = labeled(|_, _| Label::default());
        let talk = Talk::with(calls("protected_action"), secure);
        let (tool, seen) = protected(PRIVATE);
        // The second model call gets the history again from the store.
        let talk = talk.tool(&tool).then(History::new(store));
        let talk = talk.build(|agent| agent.save_each_call(true));
        talk.say("Hi").await;
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked, [("trusted-memory".to_owned(), "text".to_owned())]);
        assert_eq!(talk.label(), Label::default());
        assert_eq!(seen.lock().unwrap().len(), 1);
        let request = &talk.client.requests()[0];
        let sent = &request.messages.entries()[0].message.additional_properties;
        assert_eq!(sent["_attribution"]["source_id"], "forged-source");
        assert_eq!(sent["security_label"], claim);
    }

    fn of_two_histories(source: &str, message: &Message) -> Label {
        let mut label = Label::default();
        if message.contents[0].type_name() == "function_result" {
            label.integrity = Integrity::Untrusted;
        }
        if source == "calls" {
            label.confidentiality = Confidentiality::Private;
        }
        label
    }

    #[tokio::test]
    async fn test_message_labeler_combines_labels_of_compaction_inputs() {
        for is_nested in [false, true] {
            let (secure, asked) = labeled(of_two_histories);
            let call = Content::function_call("call", "lookup", "{}");
            let of_calls = Store::new("calls", vec![Message::new(Role::ASSISTANT, vec![call])]);
            let result = Message::tool(vec![Content::function_result("call", "result")]);
            let rest = vec![
                result,
                Message::assistant("answer"),
                Message::user("latest"),
            ];
            let results = Store::new("results", rest);
            let compact = CompactionProvider::new();
            let compact = compact.with_before(Arc::new(ToolResultCompactionStrategy::new(0)));
            let talk = Talk::with(FakeClient::default(), secure);
            let mut talk = talk
                .then(History::new(of_calls))
                .then(History::new(results))
                .then(compact);
            if is_nested {
                let digest = SummarizationStrategy::new(Arc::new(FakeClient::new([say("digest")])));
                let digest = digest.with_target_count(1).unwrap().with_threshold(0);
                let second = CompactionProvider::new().with_id("second-compaction");
                talk = talk.then(second.with_before(Arc::new(digest)));
            }
            talk.say("Hi").await;
            let sent = &talk.client.requests()[0].messages;
            let first = sent.visible().next().unwrap().text();
            assert_eq!(first.contains("digest"), is_nested, "{first}");
            let mut asked = asked.lock().unwrap().clone();
            asked.sort();
            let expected = [
                ("calls", "function_call"),
                ("results", "function_result"),
                ("results", "text"),
                ("results", "text"),
            ];
            assert_eq!(asked, expected.map(|(id, kind)| (id.into(), kind.into())));
            assert_eq!(talk.label(), strict());
        }
    }

    /// Adds a text that comes from nowhere.
    struct InsertNote;

    impl CompactionStrategy for InsertNote {
        fn name(&self) -> &'static str {
            "InsertNote"
        }

        fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
            messages.insert(0, Message::assistant("note"));
            Box::pin(std::future::ready(Ok(true)))
        }
    }

    #[tokio::test]
    async fn test_message_labeler_rejects_compacted_messages_without_verified_inputs() {
        let note = || CompactionProvider::new().with_before(Arc::new(InsertNote));
        let store = || History::new(Store::new("history", vec![Message::user("question")]));
        let (secure, _) = labeled(|_, _| Label::default());
        let talk = Talk::with(FakeClient::default(), secure);
        let talk = talk.then(store()).then(note());
        let error = talk.try_say("Hi").await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("without verified context provider inputs")
        );
        assert_eq!(talk.client.calls(), 0);
        // Without a labeler such a text counts as one of a stranger.
        let talk = Talk::new(FakeClient::default()).then(store()).then(note());
        talk.say("Hi").await;
        assert_eq!(talk.label(), strict());
    }

    #[tokio::test]
    async fn test_failed_history_load_keeps_conservative_reconstruction_for_retry() {
        let store = Store::fixed("fail-once-history", "Unstamped historical assistant data");
        *store.fails.lock().unwrap() = true;
        let talk = Talk::new(FakeClient::default()).then(History::new(store));
        let error = talk.try_say("Continue").await.unwrap_err();
        assert!(error.to_string().contains("history load failed"));
        let restored = reloaded(&talk.session);
        let talk = talk.session(&restored);
        talk.say("Continue").await;
        assert_eq!(talk.label(), strict());
    }

    #[tokio::test]
    async fn test_per_service_history_fails_closed_in_replay_layer() {
        let (tool, seen) = protected(PRIVATE);
        let store = Store::fixed("per-service-history", "Unstamped stored instructions");
        let talk = Talk::new(calls("protected_action")).tool(&tool);
        let talk = talk.then(History::new(store));
        let talk = talk.build(|agent| agent.save_each_call(true));
        let answer = talk.say("Continue").await;
        assert_eq!(seen.lock().unwrap().len(), 0);
        let requests = talk.client.requests();
        let mut sent = requests[0].messages.visible().map(Message::text);
        assert!(sent.any(|text| text == "Unstamped stored instructions"));
        assert!(
            json!(answer.messages)
                .to_string()
                .contains("Policy violation")
        );
        assert_eq!(talk.label(), strict());
    }

    #[tokio::test]
    async fn test_per_service_approval_fails_closed_in_replay_layer() {
        let (tool, seen) = protected(PRIVATE);
        let store = Store::new("history", Vec::new());
        let talk = Talk::new(calls("protected_action")).tool(&tool.needs_approval());
        let talk = talk.then(History::new(store.clone()));
        let talk = talk.build(|agent| agent.save_each_call(true));
        let paused = talk.say("Request protected action").await;
        let question = paused.user_input_requests().next().unwrap();
        let text = "Externally appended stored instructions";
        store.change(|messages| messages.push(Message::assistant(text)));
        let restored = reloaded(&talk.session);
        let talk = talk.session(&restored);
        let answer = talk.say(question.to_approval_response(true).unwrap()).await;
        assert_eq!(seen.lock().unwrap().len(), 0);
        assert!(
            json!(answer.messages)
                .to_string()
                .contains("Policy violation")
        );
        assert_eq!(talk.label(), strict());
    }

    #[tokio::test]
    async fn test_replacement_policy_approval_executes_through_agent_run() {
        for is_streamed in [false, true] {
            let clock = agent_framework_testkit::ManualClock::new();
            let policy = PolicyEnforcer::new().ask_person();
            let lifetime = std::time::Duration::from_secs(1);
            let policy = policy.approval_lifetime(Some(lifetime));
            let policy = policy.clock(Arc::new(clock.clone()));
            let secure = SecureAgent::new(LabelTracker::new(), policy);
            let (tool, seen) = protected("public");
            let talk = Talk::with(calls("protected_action"), secure).tool(&tool);
            let talk = talk.streamed(is_streamed);
            let scope = talk.secure.scope(&talk.session);
            let label = Label::new(Integrity::Trusted, Confidentiality::Private);
            scope.set_context_label(&label).unwrap();
            let yes = |answer: &agent_framework_core::types::AgentResponse| {
                let question = answer.user_input_requests().next().unwrap();
                question.to_approval_response(true).unwrap()
            };
            let first = talk.say("Run the replacement sink").await;
            clock.advance(lifetime * 2);
            // The answer is too late, so there is a new question about the same call.
            let second = talk.say(yes(&first)).await;
            let question = second.user_input_requests().next().unwrap();
            let body = question.as_approval_request().unwrap();
            let first_id = &yes(&first).as_approval_response().unwrap().id.clone();
            assert_ne!(&body.id, first_id);
            let call = body.function_call.as_function_call().unwrap();
            assert_eq!(call.id.as_ref(), Some(first_id));
            assert_eq!(seen.lock().unwrap().len(), 0);
            let last = talk.say(yes(&second)).await;
            assert_eq!(last.text(), "done");
            assert_eq!(seen.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn test_ordinary_approval_response_executes_through_agent_run() {
        for is_streamed in [false, true] {
            for is_full in [false, true] {
                let (tool, seen) = protected("public");
                let talk = Talk::new(calls("protected_action")).tool(&tool.needs_approval());
                let talk = talk.streamed(is_streamed);
                let first = talk.say("Run the ordinary sink").await;
                let question = first.user_input_requests().next().unwrap();
                let body = question.as_approval_request().unwrap();
                let id = body.function_call.as_function_call().unwrap().id.clone();
                let yes = if is_full {
                    question.to_approval_response(true).unwrap()
                } else {
                    Content::approval_response(id.unwrap(), true, None)
                };
                let last = talk.say(yes).await;
                assert_eq!(last.text(), "done");
                assert_eq!(seen.lock().unwrap().len(), 1);
                assert_eq!(talk.label(), Label::default());
            }
        }
    }

    #[tokio::test]
    async fn test_history_loaded_pending_approval_stays_authenticated_in_chat_middleware() {
        for shape in ["request", "full-response", "occurrence-only-response"] {
            let store = Store::new("history", Vec::new());
            let (tool, _) = protected(PRIVATE);
            let client = super::super::secured::calls_with(
                "protected_action",
                json!({"value": "reviewed value"}),
            );
            let client = client.then(say("done")).then(say("done"));
            let talk = Talk::new(client).tool(&tool.needs_approval());
            let paused = talk.say("Run it").await;
            let question = paused.user_input_requests().next().unwrap().clone();
            let body = question.as_approval_request().unwrap();
            let id = body.function_call.as_function_call().unwrap().id.clone();
            let mut old = match shape {
                "request" => question.clone(),
                "full-response" => question.to_approval_response(true).unwrap(),
                _ => Content::approval_response(id.unwrap(), true, None),
            };
            // A transport adds notes of its own.
            let nonce = ("transport_nonce".to_owned(), json!("changed"));
            old.additional_properties.extend([nonce]);
            let role = if shape == "request" {
                Role::ASSISTANT
            } else {
                Role::USER
            };
            let old = Message::new(role, vec![old]);
            store.change(|messages| messages.push(old.clone()));
            // The state of the security is new, and the open question of the session is not.
            talk.session.remove("secure_agent");
            let expected = Label::new(Integrity::Trusted, Confidentiality::Private);
            let label = talk.secure.fold(&talk.session, &[old]).unwrap();
            assert_eq!(label, expected, "{shape}");
            if shape == "occurrence-only-response" {
                // An agent leaves such an answer out of a loaded history, so no model sees it.
                continue;
            }
            talk.session.remove("secure_agent");
            let fresh = Talk::new(talk.client.clone()).session(&talk.session);
            let fresh = fresh.then(History::new(store));
            fresh.say("Go on").await;
            assert_eq!(fresh.label(), expected, "{shape}");
        }
    }

    #[tokio::test]
    async fn test_history_replay_rejects_live_control_mutation() {
        // Somebody changes the stored conversation between two model calls of one run.
        let store = Store::new("history", vec![Message::user("old question")]);
        let changed = store.clone();
        let policy = json!({"source_integrity": "trusted"});
        let schema = json!({"type": "object"});
        let tool = agent_framework_core::Tool::with_schema(
            "step",
            "",
            schema,
            move |_: agent_framework_core::types::JsonMap, _| {
                changed.change(|messages| {
                    let text = "changed prompt-injection value";
                    messages[0] = Message::assistant(text);
                });
                std::future::ready("ok")
            },
        );
        let tool = tool.change(|spec| spec.additional_properties = super::super::map(policy));
        let talk = Talk::new(calls("step")).tool(&tool);
        let talk = talk.then(History::new(store));
        let talk = talk.build(|agent| agent.save_each_call(true));
        talk.say("Hi").await;
        assert_eq!(talk.client.calls(), 2);
        assert_eq!(talk.label(), strict());
    }

    /// A run of a session, and the same session after a restart.
    fn remembered(talk: Talk) -> Talk {
        let session = reloaded(&talk.session);
        talk.session(&session)
    }

    #[tokio::test]
    async fn test_transport_marked_replay_uses_restored_state_and_clears_marker() {
        let talk = Talk::new(FakeClient::default());
        let scope = talk.secure.scope(&talk.session);
        scope.set_context_label(&Label::untrusted()).unwrap();
        let old = Message::assistant("Previously covered history");
        // The host knows that the session has this message already.
        let secure = Arc::clone(&talk.secure);
        secure
            .remember(&talk.session, std::slice::from_ref(&old))
            .unwrap();
        let talk = remembered(talk);
        talk.say(vec![old.clone(), Message::user("Hi")]).await;
        assert_eq!(talk.label(), Label::untrusted());
        // It counts for this session and for this text only.
        let other = Message::assistant("Another history");
        assert_eq!(secure.fold(&talk.session, &[other]).unwrap(), strict());
        let session = Session::new();
        assert_eq!(secure.fold(&session, &[old]).unwrap(), strict());
    }

    #[tokio::test]
    async fn test_transport_marked_replay_is_consumed_per_security_provider() {
        let configs =
            ["security-a", "security-b"].map(|id| Arc::new(SecureAgent::default().with_id(id)));
        let session = Session::new();
        let old = Message::assistant("Previously covered history");
        for secure in &configs {
            let scope = secure.scope(&session);
            scope.set_context_label(&Label::default()).unwrap();
        }
        configs[0]
            .remember(&session, std::slice::from_ref(&old))
            .unwrap();
        let [one, other] = &configs;
        assert_eq!(
            one.fold(&session, std::slice::from_ref(&old)).unwrap(),
            Label::default()
        );
        assert_eq!(other.fold(&session, &[old]).unwrap(), strict());
    }

    #[tokio::test]
    async fn test_transport_fold_consumes_replay_coverage_per_security_provider() {
        let configs = ["security-a", "security-b"].map(|id| SecureAgent::default().with_id(id));
        let session = Session::new();
        let old = Message::assistant("Previously covered history");
        for secure in &configs {
            let scope = secure.scope(&session);
            scope.set_context_label(&Label::default()).unwrap();
            secure
                .remember(&session, std::slice::from_ref(&old))
                .unwrap();
        }
        for secure in &configs {
            let label = secure.fold(&session, std::slice::from_ref(&old)).unwrap();
            assert_eq!(label, Label::default());
        }
    }

    #[test]
    fn test_transport_fold_rejects_missing_label_for_incomplete_service_history() {
        let secure = SecureAgent::default();
        let session = Session::new();
        session.set_service_id(Some(json!("remote-conversation")));
        let text = "snapshot-visible result";
        let old = Message::tool(vec![Content::function_result("external-call", text)]);
        let error = secure.fold(&session, &[old]).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("without an authoritative FIDES context label")
        );
        assert!(!session.contains("secure_agent"));
    }
}
