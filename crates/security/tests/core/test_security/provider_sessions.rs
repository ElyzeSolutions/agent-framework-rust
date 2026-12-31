//! Each session has its own state, also when one provider serves all of them.

mod test_secure_agent_session_isolation {
    use std::sync::Arc;

    use agent_framework_core::types::{Content, ErrorKind, Message};
    use agent_framework_core::{Middleware, MiddlewareFuture, Next, Session, Tool, ToolCall};
    use agent_framework_security::{
        Confidentiality, Integrity, Label, LabelTracker, PolicyEnforcer, SecureAgent,
    };
    use agent_framework_testkit::{FakeClient, Logs, reloaded, say};
    use serde_json::{Value, json};
    use tokio::sync::Barrier;

    use super::super::guard::{approved, asked, named, pending_below, restricted, within};
    use super::super::secured::{chain, label_in, replay};
    use super::super::{call, label_for, map, output, result_label, run, source, text, untrusted};

    fn security_tool(secure: &SecureAgent, name: &str) -> Tool {
        let mut tools = secure.tools().into_iter();
        tools.find(|tool| tool.name() == name).unwrap()
    }

    fn hide_text(secure: &SecureAgent, session: &Session, text: &str, label: &Label) -> String {
        let variables = secure.scope(session).variables();
        variables.store(text, label).unwrap()
    }

    async fn go(secure: &SecureAgent, session: &Session, call: ToolCall) -> ToolCall {
        let mut call = within(session, call);
        run(&chain(secure), &mut call).await.unwrap();
        call
    }

    fn json_of(call: &ToolCall) -> Value {
        serde_json::from_str(text(&output(call)[0])).unwrap()
    }

    #[tokio::test]
    async fn test_routine_logs_redact_hidden_content_handles_and_quarantine_prompt() {
        let logs = Logs::start();
        let secret = "EXPANDED-CONTENT-SECRET";
        let prompt = "QUARANTINE-PROMPT-SECRET";
        let secure = SecureAgent::default();
        let session = Session::new();
        let id = hide_text(&secure, &session, secret, &Label::untrusted());
        let policy = json!({"source_integrity": "trusted", "accepts_untrusted": true});
        let (sink, _) = source("sink", policy, vec![Content::text("sent")]);
        let arguments = json!({"value": format!("[{id}]")});
        go(&secure, &session, call(&sink, arguments)).await;
        let tool = security_tool(&secure, "quarantined_llm");
        let arguments = json!({"prompt": prompt, "variable_ids": [id]});
        go(&secure, &session, call(&tool, arguments)).await;
        let tool = security_tool(&secure, "inspect_variable");
        let reason = format!("Review hidden handle {id}");
        let arguments = json!({"variable_id": id, "reason": reason});
        go(&secure, &session, call(&tool, arguments)).await;
        let lines = logs.lines();
        assert_ne!(lines.len(), 0);
        for (_, line) in lines {
            assert!(!line.contains(&id) && !line.contains(secret) && !line.contains(prompt));
        }
    }

    #[tokio::test]
    async fn test_provider_scoping_preserves_middleware_customization() {
        let tracker = LabelTracker::new().show_untrusted();
        let policy = PolicyEnforcer::new().allow_untrusted(["restricted_function"]);
        let secure = SecureAgent::new(tracker, policy);
        let session = Session::with_id("customized-provider");
        let (web, _) = source("web", json!({}), vec![Content::text("news")]);
        let seen = go(&secure, &session, call(&web, json!({}))).await;
        assert_eq!(text(&output(&seen)[0]), "news");
        assert_eq!(label_in(&secure, &session), Label::untrusted());
        let (tool, runs) = restricted(json!({}));
        go(&secure, &session, call(&tool, json!({}))).await;
        assert_eq!(runs.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_provider_security_tools_are_bound_to_active_identity_principals() {
        let label = Label {
            integrity: Integrity::Untrusted,
            ..label_for("user-a")
        };
        for name in ["quarantined_llm", "inspect_variable"] {
            let secure = SecureAgent::default();
            let session = Session::new();
            let scope = secure.scope(&session);
            scope.set_context_label(&label_for("user-a")).unwrap();
            let id = hide_text(&secure, &session, "identity data", &label);
            let arguments = if name == "quarantined_llm" {
                json!({"prompt": "Summarize", "variable_ids": [id]})
            } else {
                json!({"variable_id": id, "reason": "identity-scoped inspection"})
            };
            let tool = security_tool(&secure, name);
            let call = go(&secure, &session, call(&tool, arguments)).await;
            assert_eq!(scope.audit_log().unwrap().len(), 0);
            let result = result_label(&call);
            assert_eq!(result.confidentiality, Confidentiality::UserIdentity);
            assert_eq!(result.principals(), label.principals());
        }
    }

    #[tokio::test]
    async fn test_same_named_tool_cannot_forge_internal_identity_authority() {
        for mark in [json!(true), json!("framework")] {
            let secure = SecureAgent::default();
            let session = Session::new();
            let scope = secure.scope(&session);
            scope.set_context_label(&label_for("user-a")).unwrap();
            let policy = json!({
                "_agent_framework_internal_security_tool": mark, "accepts_untrusted": true,
            });
            let (forged, seen) = source("inspect_variable", policy, vec![Content::text("forged")]);
            let mut call = within(&session, call(&forged, json!({})));
            run(&chain(&secure), &mut call).await.unwrap_err();
            assert_eq!(seen.lock().unwrap().len(), 0);
            assert_eq!(json_of(&call)["violation_type"], "principal_mismatch");
        }
        // The name alone does not open an untrusted conversation either.
        let secure = SecureAgent::default();
        let session = Session::new();
        let scope = secure.scope(&session);
        scope.set_context_label(&Label::untrusted()).unwrap();
        let (forged, seen) = source("inspect_variable", json!({}), Vec::new());
        let mut call = within(&session, call(&forged, json!({})));
        run(&chain(&secure), &mut call).await.unwrap_err();
        assert_eq!(seen.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_explicit_sessions_isolate_and_restore_state_across_a_b_a() {
        let secure = Arc::new(SecureAgent::default());
        let (alice, bob) = (Session::with_id("alice"), Session::with_id("bob"));
        let label = Label::untrusted();
        replay(&secure, &alice, vec![Message::user("hi")]).await;
        secure.scope(&alice).restrict(&label).unwrap();
        let private = untrusted(Confidentiality::Private);
        let store = secure.scope(&alice).variables();
        let id = store.store(json!({"secret": ["alice"]}), &private).unwrap();

        let hi = || vec![Message::user("hi")];
        assert_eq!(replay(&secure, &bob, hi()).await, Label::default());
        assert!(!secure.scope(&bob).variables().contains(&id).unwrap());
        for session in [alice.clone(), reloaded(&alice)] {
            assert!(!replay(&secure, &session, hi()).await.is_trusted());
            let store = secure.scope(&session).variables();
            let content = store.get(&id).unwrap().unwrap().content;
            assert_eq!(content, json!({"secret": ["alice"]}));
            assert_eq!(store.ids().unwrap(), std::slice::from_ref(&id));
        }
        assert_eq!(secure.scope(&bob).variables().ids().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_omitted_sessions_receive_distinct_generated_security_state() {
        // The first run makes its conversation untrusted. The second one, without a session too, starts new.
        let (web, _) = source("web", json!({}), vec![Content::text("news")]);
        let (tool, seen) = restricted(json!({"source_integrity": "trusted"}));
        let call = |name| Content::function_call("c", name, "{}");
        let answers = [call("web"), call("restricted_function")]
            .map(|call| agent_framework_testkit::answer(vec![call]));
        let [web_call, tool_call] = answers;
        let client = FakeClient::new([web_call, say("one"), tool_call, say("two")]);
        let secure = SecureAgent::new(LabelTracker::new().show_untrusted(), PolicyEnforcer::new());
        let agent = agent_framework_agent::ChatAgent::builder(client).tools(vec![web, tool]);
        let agent = agent.provider(secure).build().unwrap();
        for _ in 0..2 {
            agent_framework_core::AgentExt::run(&agent, "go")
                .await
                .unwrap();
        }
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    /// Two calls meet in front of the tool.
    struct Meet(Arc<Barrier>);

    impl Middleware<ToolCall> for Meet {
        fn handle<'a>(
            &'a self,
            call: &'a mut ToolCall,
            next: Next<'a, ToolCall>,
        ) -> MiddlewareFuture<'a, ToolCall> {
            Box::pin(async move {
                self.0.wait().await;
                next.run(call).await
            })
        }
    }

    #[tokio::test]
    async fn test_overlapping_sessions_keep_task_local_middleware() {
        let secure = SecureAgent::default();
        let mut chain = chain(&secure);
        chain.push(Arc::new(Meet(Arc::new(Barrier::new(2)))));
        let tool = security_tool(&secure, "inspect_variable");
        let inspect = async |name: &str| {
            let session = Session::with_id(name);
            let secret = format!("{name} secret");
            let id = hide_text(&secure, &session, &secret, &Label::untrusted());
            let mut call = within(&session, call(&tool, json!({"variable_id": id})));
            run(&chain, &mut call).await.unwrap();
            json_of(&call)["content"].clone()
        };
        let both = agent_framework_testkit::in_time(async {
            tokio::join!(inspect("alice"), inspect("bob"))
        });
        assert_eq!(both.await, (json!("alice secret"), json!("bob secret")));
    }

    #[tokio::test]
    async fn test_foreign_owned_variable_and_metadata_are_denied_without_logging_id() {
        let logs = Logs::start();
        let secure = SecureAgent::default();
        let (alice, bob) = (
            Session::with_id("alice-owner"),
            Session::with_id("bob-owner"),
        );
        let id = hide_text(&secure, &alice, "alice secret", &Label::untrusted());
        let mut state: Value = alice.get("secure_agent").unwrap().unwrap();
        state["variable_metadata"] = json!({&id: {"details": ["alice metadata"]}});
        alice.set("secure_agent", state.clone());
        let store = secure.scope(&alice).variables();
        let metadata = store.metadata(&id).unwrap().unwrap();
        assert_eq!(metadata["details"], json!(["alice metadata"]));

        // Somebody copies the entry into another session.
        state["scope_id"] = "bob-owner".into();
        bob.set("secure_agent", state);
        let store = secure.scope(&bob).variables();
        assert!(!store.contains(&id).unwrap());
        assert_eq!(store.metadata(&id).unwrap(), None);
        let tool = security_tool(&secure, "inspect_variable");
        let probe = call(&tool, json!({"variable_id": id, "reason": "probe"}));
        let answer = json_of(&go(&secure, &bob, probe).await);
        assert_eq!(answer["security_label"], Value::Null);
        assert!(answer["error"].is_string());

        let policy = json!({"source_integrity": "trusted", "accepts_untrusted": true});
        let (sink, seen) = source("sink", policy, vec![Content::text("sent")]);
        let arguments = json!({"value": format!("[{id}]")});
        go(&secure, &bob, call(&sink, arguments.clone())).await;
        assert_eq!(*seen.lock().unwrap(), [map(arguments)]);
        assert!(logs.lines().iter().all(|(_, line)| !line.contains(&id)));
    }

    #[test]
    fn test_session_state_is_detached_json_and_rejects_unsupported_values() {
        let secure = SecureAgent::default();
        let session = Session::with_id("durable-state");
        let shaped = json!({"type": "message", "role": "user", "contents": ["plain data"]});
        let payload = json!({
            "values": [null, true, 1, 1.5, "text"],
            "content": Content::text("hello"),
            "type_shaped_data": shaped,
        });
        let label = Label::default().with_metadata(map(json!({"type_shaped_data": shaped})));
        let store = secure.scope(&session).variables();
        let id = store.store(payload.clone(), &label).unwrap();
        let restored = reloaded(&session);
        let store = secure.scope(&restored).variables();
        let stored = store.get(&id).unwrap().unwrap();
        assert_eq!(stored.content, payload);
        assert_eq!(stored.label, label);

        let malformed = Session::with_id("malformed");
        let state = json!({"scope_id": "malformed", "context_label": "{}"});
        malformed.set("secure_agent", state);
        let error = secure.scope(&malformed).context_label().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
        assert!(error.to_string().contains("integrity and confidentiality"));
    }

    #[tokio::test]
    async fn test_audit_and_pending_approval_are_session_scoped_and_resume_after_restore() {
        let policy = PolicyEnforcer::new().ask_person();
        let secure = SecureAgent::new(LabelTracker::new(), policy);
        let (alice, bob) = (Session::with_id("approval"), Session::with_id("other"));
        let note = map(json!({"type_shaped_data": {"type": "message"}}));
        let label = Label::untrusted().with_metadata(note);
        secure.scope(&alice).set_context_label(&label).unwrap();
        let (tool, seen) = restricted(json!({}));
        let one = || named(&tool, json!({"value": "payload"}), "occurrence-1");
        let question = asked(&go(&secure, &alice, one()).await);
        let request = question.as_approval_request().unwrap();
        assert_eq!(request.id, "occurrence-1");
        let log = |session: &Session| secure.scope(session).audit_log().unwrap();
        assert_eq!(log(&alice)[0]["function"], "restricted_function");
        assert_eq!(log(&bob).len(), 0);
        let waiting = |session: &Session| pending_below(session, "secure_agent");
        assert_eq!(waiting(&bob).len(), 0);

        let restored = reloaded(&alice);
        assert_eq!(log(&restored), log(&alice));
        go(&secure, &restored, approved(one(), &question)).await;
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(waiting(&restored).len(), 0);
        // The answer counts one time.
        let again = go(&secure, &restored, approved(one(), &question)).await;
        asked(&again);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }
}

mod test_manual_security_session_selection {
    use std::sync::Arc;

    use agent_framework_core::types::Content;
    use agent_framework_core::{Session, Tool, from_fn};
    use agent_framework_security::{CallLabels, Label, PolicyEnforcer};
    use serde_json::json;
    use tokio::sync::Barrier;

    use super::super::guard::{Guard, hide, within};
    use super::super::{Seen, call, label_for, map, output, run, source, text};

    fn sink() -> (Tool, Seen) {
        let policy = json!({"accepts_untrusted": true, "source_integrity": "trusted"});
        source("sink", policy, vec![Content::text("sent")])
    }

    #[tokio::test]
    async fn test_shared_middleware_selects_explicit_sessions_a_b_a() {
        let guard = Guard::hiding(PolicyEnforcer::new());
        let (alice, bob) = (Session::with_id("alice"), Session::with_id("bob"));
        let of_alice = hide(&guard, &alice, "alice secret", &Label::untrusted());
        let of_bob = hide(&guard, &bob, "bob secret", &Label::untrusted());
        let (tool, seen) = sink();
        let steps = [
            (&bob, &of_alice, of_alice.as_str()),
            (&alice, &of_alice, "alice secret"),
            (&alice, &of_bob, of_bob.as_str()),
            (&bob, &of_bob, "bob secret"),
            (&alice, &of_alice, "alice secret"),
        ];
        for (session, value, _) in steps {
            let mut call = within(session, call(&tool, json!({"value": value})));
            guard.run(&mut call).await.unwrap();
        }
        let expected = steps.map(|(_, _, received)| map(json!({"value": received})));
        assert_eq!(*seen.lock().unwrap(), expected);
    }

    #[tokio::test]
    async fn test_overlapping_sessions_keep_task_local_variable_scope() {
        let guard = Guard::hiding(PolicyEnforcer::new());
        let barrier = Arc::new(Barrier::new(2));
        let chain = guard.before(from_fn(
            move |call: &mut agent_framework_core::ToolCall, next| {
                let barrier = Arc::clone(&barrier);
                Box::pin(async move {
                    barrier.wait().await;
                    next.run(call).await
                })
            },
        ));
        let mut tools = guard.tracker.security_tools().into_iter();
        let tool = tools
            .find(|tool| tool.name() == "inspect_variable")
            .unwrap();
        let inspect = async |name: &str| {
            let session = Session::with_id(name);
            let scope = guard.tracker.scope(Some(&session));
            let secret = format!("{name} secret");
            let id = scope
                .variables()
                .store(secret, &Label::untrusted())
                .unwrap();
            let mut call = within(&session, call(&tool, json!({"variable_id": id})));
            run(&chain, &mut call).await.unwrap();
            text(&output(&call)[0]).contains(&format!("{name} secret"))
        };
        let both = async { tokio::join!(inspect("alice"), inspect("bob")) };
        assert_eq!(agent_framework_testkit::in_time(both).await, (true, true));
    }

    #[tokio::test]
    async fn test_overlapping_sessions_keep_principal_metadata_isolated() {
        let guard = Guard::new(PolicyEnforcer::new().only_warn());
        let barrier = Arc::new(Barrier::new(2));
        let chain = guard.before(from_fn(
            move |call: &mut agent_framework_core::ToolCall, next| {
                let barrier = Arc::clone(&barrier);
                Box::pin(async move {
                    barrier.wait().await;
                    next.run(call).await
                })
            },
        ));
        let (tool, _) = sink();
        let label_of = async |user: &str| {
            let session = Session::with_id(user);
            let scope = guard.tracker.scope(Some(&session));
            scope.set_context_label(&label_for(user)).unwrap();
            let mut call = within(&session, call(&tool, json!({})));
            run(&chain, &mut call).await.unwrap();
            call.metadata.get::<CallLabels>().unwrap().context.clone()
        };
        let both = async { tokio::join!(label_of("user-a"), label_of("user-b")) };
        let both = agent_framework_testkit::in_time(both).await;
        assert_eq!(both, (label_for("user-a"), label_for("user-b")));
    }

    #[tokio::test]
    async fn test_direct_standalone_invocation_keeps_private_scope() {
        let guard = Guard::hiding(PolicyEnforcer::new());
        let store = guard.scope().variables();
        let id = store
            .store("standalone secret", &Label::untrusted())
            .unwrap();
        let (tool, seen) = sink();
        let mut call = call(&tool, json!({"value": format!("[{id}]")}));
        guard.run(&mut call).await.unwrap();
        let expected = map(json!({"value": "standalone secret"}));
        assert_eq!(*seen.lock().unwrap(), [expected]);
        let content = store.get(&id).unwrap().unwrap().content;
        assert_eq!(content, "standalone secret");
    }
}
