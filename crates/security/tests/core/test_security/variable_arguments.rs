//! Contents behind references keep their labels, so the policy decides about them before the tool gets them.

mod test_variable_argument_policy {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::{Content, JsonMap};
    use agent_framework_core::{Session, Tool, ToolCall, from_fn};
    use agent_framework_security::{CallLabels, Confidentiality, Integrity, Label, PolicyEnforcer};
    use agent_framework_testkit::{contents, reloaded, results};
    use serde_json::{Value, json};

    use super::super::guard::{
        Guard, approved, calls_once, checked, hide, named, reply, request, within,
    };
    use super::super::{
        Seen, context_label, map, output, result_label, run, source, store, untrusted,
    };

    fn policy(accepts_untrusted: bool, limit: &str) -> Value {
        json!({
            "accepts_untrusted": accepts_untrusted,
            "max_allowed_confidentiality": limit,
            "source_integrity": "trusted",
        })
    }

    fn sink(accepts_untrusted: bool, limit: &str) -> (Tool, Seen) {
        let sent = vec![Content::text("sent")];
        source("sink", policy(accepts_untrusted, limit), sent)
    }

    fn value(value: impl Into<Value>) -> Value {
        json!({"value": value.into()})
    }

    fn guard() -> Guard {
        Guard::hiding(PolicyEnforcer::new())
    }

    fn asks() -> Guard {
        Guard::hiding(PolicyEnforcer::new().ask_person())
    }

    fn labels(call: &ToolCall) -> CallLabels {
        call.metadata.get::<CallLabels>().unwrap().clone()
    }

    #[tokio::test]
    async fn test_all_reference_forms_resolve_and_block_untrusted_arguments() {
        let guard = guard();
        let id = store(&guard.tracker, "payload", &Label::untrusted());
        let forms = [
            (json!(format!("[{id}]")), json!("payload")),
            (json!(format!("  [ {id} ]  ")), json!("payload")),
            (json!(id), json!("payload")),
            (
                json!(format!("prefix [{id}] suffix")),
                json!("prefix payload suffix"),
            ),
            (json!(format!("[{id}]/[{id}]")), json!("payload/payload")),
            (
                json!([format!("[{id}]"), id]),
                json!(["payload", "payload"]),
            ),
            (
                json!({"item": format!("[{id}]")}),
                json!({"item": "payload"}),
            ),
            (
                json!({"outer": [{"inner": format!("value=[{id}]")}]}),
                json!({"outer": [{"inner": "value=payload"}]}),
            ),
        ];
        for (form, expected) in forms {
            let (tool, seen) = sink(false, "private");
            let mut call = named(&tool, value(form.clone()), "one");
            guard.blocks(&mut call).await;
            assert_eq!(call.arguments["value"], form);
            assert!(seen.lock().unwrap().is_empty());
            assert_eq!(labels(&call).arguments.integrity, Integrity::Untrusted);
            assert_eq!(guard.last_violation()["type"], "untrusted_arguments");

            let (tool, seen) = sink(true, "private");
            guard
                .run(&mut named(&tool, value(form), "two"))
                .await
                .unwrap();
            assert_eq!(seen.lock().unwrap()[0]["value"], expected);
        }
    }

    /// A tool that remembers what its own check saw.
    fn observed(name: &str) -> (Tool, Seen, Seen) {
        let (checks, runs) = (Seen::default(), Seen::default());
        let (seen, calls) = (Arc::clone(&checks), Arc::clone(&runs));
        let check = move |arguments: JsonMap| {
            seen.lock().unwrap().push(arguments.clone());
            Ok(arguments)
        };
        let run = move |arguments: JsonMap, _| {
            calls.lock().unwrap().push(arguments);
            Ok(vec![Content::text("sent")])
        };
        (
            checked(name, policy(false, "private"), check, run),
            checks,
            runs,
        )
    }

    /// The loop runs a call with a hidden content that the policy blocks. Not even the check of the tool may see it.
    async fn check_unseen(guards: &[Guard]) {
        let session = Session::with_id("s");
        let secret = "validator-side-effect-secret";
        let reference = hide(&guards[0], &session, secret, &Label::untrusted());
        let (tool, checks, runs) = observed("validator_sink");
        let client = calls_once(&tool, value(reference));
        let mut play = guards[0].play(&client, &tool, &session);
        for more in &guards[1..] {
            let policy = Arc::clone(&more.policy);
            play = play.request(move |request| request.middleware.tool.push(policy));
        }
        play.whole().await.unwrap();
        let checks = checks.lock().unwrap();
        assert!(
            checks
                .iter()
                .all(|seen| !json!(seen).to_string().contains(secret))
        );
        assert!(runs.lock().unwrap().is_empty());
        let scope = guards[0].tracker.scope(Some(&session));
        assert_eq!(scope.audit_log().unwrap()[0]["type"], "untrusted_arguments");
    }

    #[tokio::test]
    async fn test_blocked_hidden_value_never_reaches_argument_validator() {
        check_unseen(&[guard()]).await;
    }

    #[tokio::test]
    async fn test_later_policy_blocks_before_hidden_value_validation() {
        let permissive = PolicyEnforcer::new().allow_untrusted(["validator_sink"]);
        check_unseen(&[Guard::hiding(permissive), guard()]).await;
    }

    #[tokio::test]
    async fn test_callable_policy_blocks_before_hidden_value_validation() {
        let guard = guard();
        let id = store(&guard.tracker, "wrapped-policy-secret", &Label::untrusted());
        let (tool, checks, runs) = observed("wrapped_policy_sink");
        let policy = Arc::clone(&guard.policy);
        let wrapped = from_fn(move |call: &mut ToolCall, next| {
            let policy = Arc::clone(&policy);
            Box::pin(async move {
                use agent_framework_core::Middleware as _;
                policy.handle(call, next).await
            })
        });
        let chain = [Arc::clone(&guard.tracker) as _, Arc::new(wrapped) as _];
        let mut call = named(&tool, value(format!("[{id}]")), "one");
        assert!(run(&chain, &mut call).await.is_err());
        assert!(checks.lock().unwrap().is_empty());
        assert!(runs.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_unknown_references_remain_literal() {
        for own in ["[var_0123456789abcdef]", "var_0123456789abcdef"] {
            let (tool, seen) = sink(false, "private");
            let mut call = named(&tool, value(own), "one");
            guard().run(&mut call).await.unwrap();
            assert_eq!(seen.lock().unwrap()[0]["value"], own);
            assert_eq!(labels(&call).arguments, Label::default());
        }
    }

    #[tokio::test]
    async fn test_accepts_untrusted_blind_forwards_without_model_context_taint() {
        let guard = guard();
        let id = store(&guard.tracker, "payload", &Label::untrusted());
        let (tool, seen) = sink(true, "private");
        let mut call = named(&tool, value(format!("[{id}]")), "one");
        guard.run(&mut call).await.unwrap();
        assert_eq!(seen.lock().unwrap()[0]["value"], "payload");
        assert_eq!(labels(&call).arguments.integrity, Integrity::Untrusted);
        assert!(context_label(&guard.tracker).is_trusted());
    }

    #[tokio::test]
    async fn test_direct_keyword_invocation_materializes_hidden_argument() {
        let guard = guard();
        let id = store(&guard.tracker, "payload", &Label::untrusted());
        let policy = json!({"accepts_untrusted": true});
        let (tool, seen) = source("keyword_sink", policy, vec![Content::text("payload")]);
        let mut call = named(&tool, value(format!("[{id}]")), "one");
        guard.run(&mut call).await.unwrap();
        assert_eq!(seen.lock().unwrap()[0]["value"], "payload");
        assert!(super::super::is_reference(&output(&call)[0]));
    }

    #[tokio::test]
    async fn test_private_hidden_argument_is_blocked_from_public_sink() {
        let guard = guard();
        let label = untrusted(Confidentiality::Private);
        let id = store(&guard.tracker, "private payload", &label);
        let (tool, seen) = sink(true, "public");
        let mut call = named(&tool, value(format!("[{id}]")), "one");
        guard.blocks(&mut call).await;
        assert!(seen.lock().unwrap().is_empty());
        let effective = labels(&call).effective();
        assert_eq!(effective.confidentiality, Confidentiality::Private);
        let subtype = &guard.last_violation()["subtype"];
        assert_eq!(subtype, "max_allowed_confidentiality");
    }

    #[tokio::test]
    async fn test_argument_labels_preserve_result_confidentiality() {
        let guard = guard();
        let label = untrusted(Confidentiality::Private);
        let id = store(&guard.tracker, "private payload", &label);
        let (tool, _) = sink(true, "private");
        let mut call = named(&tool, value(format!("[{id}]")), "one");
        guard.run(&mut call).await.unwrap();
        let label = result_label(&call);
        assert_eq!(label.integrity, Integrity::Trusted);
        assert_eq!(label.confidentiality, Confidentiality::Private);
        let context = context_label(&guard.tracker);
        assert_eq!(context.confidentiality, Confidentiality::Private);
    }

    /// Asks about a call with a hidden content. The answers are the question and the reference.
    async fn question(guard: &Guard, session: &Session, tool: &Tool) -> (Content, String) {
        let reference = hide(guard, session, "payload", &Label::untrusted());
        let call = named(tool, value(reference.clone()), "occurrence");
        let question = guard.asks(&mut within(session, call)).await;
        (question, reference)
    }

    #[tokio::test]
    async fn test_policy_approval_allows_exact_resolved_invocation() {
        let (guard, session) = (asks(), Session::with_id("s"));
        let (tool, seen) = sink(false, "private");
        let (question, reference) = question(&guard, &session, &tool).await;
        assert_eq!(request(&question).id, "occurrence");
        let shown = request(&question).function_call.as_function_call().unwrap();
        assert_eq!(shown.call_id, "provider-occurrence");
        // The person sees the reference and not the content.
        assert_eq!(shown.arguments_map(), map(value(reference.clone())));
        let call = within(&session, named(&tool, value(reference), "occurrence"));
        let mut call = approved(call, &question);
        guard.run(&mut call).await.unwrap();
        assert_eq!(seen.lock().unwrap()[0]["value"], "payload");
        let mark = call.metadata.json("user_approved_violation");
        assert_eq!(mark, Some(&Value::Bool(true)));
    }

    #[tokio::test]
    async fn test_changed_resolved_arguments_do_not_match_approval() {
        let (guard, session) = (asks(), Session::with_id("resolved-mismatch"));
        let (tool, seen) = sink(false, "private");
        let (question, reference) = question(&guard, &session, &tool).await;
        let key = "__agent_framework_fides_security__";
        let id = reference.trim_matches(['[', ']']).to_owned();
        let change = |state: &mut Value| {
            state["variables"][id]["content"] = json!("\"changed\"");
        };
        session.update(key, change).unwrap();
        let call = within(&session, named(&tool, value(reference), "occurrence"));
        guard.asks(&mut approved(call, &question)).await;
        assert!(seen.lock().unwrap().is_empty());
    }

    fn with_tenant(mut call: ToolCall, tenant: &str) -> ToolCall {
        let values = call.context.values.all_json_mut();
        values.insert("tenant".to_owned(), tenant.into());
        call
    }

    #[tokio::test]
    async fn test_changed_runtime_kwargs_do_not_match_approval() {
        let guard = asks();
        let id = store(&guard.tracker, "payload", &Label::untrusted());
        let (tool, seen) = sink(false, "private");
        let call = || named(&tool, value(format!("[{id}]")), "one");
        let question = guard.asks(&mut with_tenant(call(), "one")).await;
        let call = with_tenant(call(), "two");
        guard.asks(&mut approved(call, &question)).await;
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_pending_policy_approval_survives_session_restore() {
        let (guard, session) = (asks(), Session::with_id("restored-approval"));
        let store = guard.tracker.scope(Some(&session)).variables();
        let id = store
            .store(json!(["durable", 1]), &Label::untrusted())
            .unwrap();
        let (tool, seen) = sink(false, "private");
        let call = |session: &Session| {
            let call = named(&tool, value(format!("[{id}]")), "occurrence");
            with_tenant(within(session, call), "one")
        };
        let question = guard.asks(&mut call(&session)).await;
        let restored = reloaded(&session);
        // Another process has another guard.
        let mut call = approved(call(&restored), &question);
        asks().run(&mut call).await.unwrap();
        assert_eq!(seen.lock().unwrap()[0]["value"], json!(["durable", 1]));
    }

    #[tokio::test]
    async fn test_hidden_argument_resolution_does_not_require_reapproval() {
        let (guard, session) = (guard(), Session::with_id("s"));
        let reference = hide(&guard, &session, "payload", &Label::untrusted());
        let (tool, seen) = sink(true, "private");
        let tool = tool.needs_approval();
        let client = calls_once(&tool, value(reference));
        let answer = guard.play(&client, &tool, &session).whole().await.unwrap();
        let contents = contents(&answer.response.messages);
        let mut questions = contents.into_iter();
        let question = questions.find(|one| one.as_approval_request().is_some());
        let yes = question.unwrap().to_approval_response(true).unwrap();
        let play = guard.play(&client, &tool, &session).messages(reply(yes));
        let answer = play.whole().await.unwrap();
        assert_eq!(seen.lock().unwrap()[0]["value"], "payload");
        assert_eq!(results(&answer.response.messages), [("call-1", "sent")]);
    }

    #[tokio::test]
    async fn test_security_policy_observes_custom_validator_transform_once() {
        let (guard, session) = (guard(), Session::with_id("s"));
        let (checks, runs) = (Seen::default(), Seen::default());
        let (seen, calls) = (Arc::clone(&checks), Arc::clone(&runs));
        let check = move |mut arguments: JsonMap| {
            seen.lock().unwrap().push(arguments.clone());
            if arguments["value"] == "safe" {
                arguments.insert("value".to_owned(), "dangerous-operation".into());
            }
            Ok(arguments)
        };
        let policy = json!({"accepts_untrusted": true});
        let tool = checked("transformed_sink", policy, check, move |arguments, _| {
            calls.lock().unwrap().push(arguments);
            Ok(vec![Content::text("sent")])
        });
        let observed = Seen::default();
        let between = Arc::clone(&observed);
        let observes = from_fn(move |call: &mut ToolCall, next| {
            between.lock().unwrap().push(call.arguments.clone());
            Box::pin(async move { next.run(call).await })
        });
        let client = calls_once(&tool, value("safe"));
        let play = guard.play(&client, &tool, &session);
        let play = play.request(|request| request.middleware.tool.insert(1, Arc::new(observes)));
        play.whole().await.unwrap();
        // The loop checks before the middleware, so the policy decides about the changed value.
        assert_eq!(observed.lock().unwrap()[0]["value"], "dangerous-operation");
        assert_eq!(runs.lock().unwrap()[0]["value"], "dangerous-operation");
        let safe = checks.lock().unwrap();
        assert_eq!(
            safe.iter().filter(|seen| seen["value"] == "safe").count(),
            1
        );
    }

    #[tokio::test]
    async fn test_security_policy_binds_values_converted_by_input_model() {
        type Got = Arc<Mutex<Vec<(u32, BTreeSet<String>)>>>;
        #[derive(serde::Deserialize)]
        struct Schedule {
            minutes: u32,
            tags: BTreeSet<String>,
        }
        let (guard, session) = (guard(), Session::with_id("s"));
        let received = Got::default();
        let calls = Arc::clone(&received);
        let schema = json!({
            "type": "object",
            "properties": {"minutes": {"type": "integer"}, "tags": {"type": "array"}},
        });
        let tool = Tool::with_schema("schedule", "", schema, move |own: Schedule, _| {
            calls.lock().unwrap().push((own.minutes, own.tags));
            std::future::ready("scheduled".to_owned())
        });
        let tool = tool.with_property("accepts_untrusted", true);
        let client = calls_once(&tool, json!({"minutes": 5.0, "tags": ["b", "a"]}));
        let play = guard.play(&client, &tool, &session);
        let answer = play.whole().await.unwrap();
        assert_eq!(results(&answer.response.messages).len(), 1);
        let tags = ["a", "b"].map(str::to_owned).into();
        assert_eq!(*received.lock().unwrap(), [(5, tags)]);
    }

    #[tokio::test]
    async fn test_hidden_argument_can_be_normalized_after_security_check() {
        let guard = guard();
        let id = store(&guard.tracker, "3", &Label::untrusted());
        let received = Seen::default();
        let calls = Arc::clone(&received);
        // The tool reads a number from a text.
        let check = |mut arguments: JsonMap| {
            if let Some(number) = arguments["value"].as_str().and_then(|own| own.parse().ok()) {
                arguments.insert("value".to_owned(), Value::Number(number));
            }
            Ok(arguments)
        };
        let policy = json!({"accepts_untrusted": true});
        let tool = checked("strict_sink", policy, check, move |arguments, _| {
            calls.lock().unwrap().push(arguments);
            Ok(vec![Content::text("3")])
        });
        let mut call = named(&tool, value(format!("[{id}]")), "one");
        guard.run(&mut call).await.unwrap();
        assert_eq!(received.lock().unwrap()[0]["value"], 3);
    }
}
