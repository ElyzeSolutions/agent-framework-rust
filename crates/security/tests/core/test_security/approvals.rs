//! The policy asks a person. The answer counts one time, for exactly the call that the person saw.

mod test_policy_enforcement_middleware {
    use std::num::NonZeroUsize;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use agent_framework_core::types::Content;
    use agent_framework_core::{MiddlewareSet, Session, ToolCall, from_fn};
    use agent_framework_security::{Confidentiality, Integrity, Label, PRINCIPALS, PolicyEnforcer};
    use agent_framework_testkit::{
        FakeClient, ManualClock, Play, contents, options, reloaded, results,
    };
    use serde_json::{Value, json};

    use super::super::guard::{
        Guard, approved, calls_once, is_replacement, named, pending, pending_below, plain, reply,
        request, restricted, told, untrusted_session, within,
    };
    use super::super::{Seen, label_for, output, person, source, text, untrusted};

    /// A guard that asks a person, in an untrusted conversation.
    fn asks() -> Guard {
        let guard = Guard::new(PolicyEnforcer::new().ask_person());
        guard.context(&Label::untrusted());
        guard
    }

    fn count(seen: &Seen) -> usize {
        seen.lock().unwrap().len()
    }

    #[tokio::test]
    async fn test_untrusted_call_requests_policy_approval() {
        let (tool, seen) = restricted(json!({}));
        let question = asks().asks(&mut named(&tool, plain(), "one")).await;
        assert_eq!(count(&seen), 0);
        assert_eq!(told(&question), ["untrusted_context"]);
        let call = request(&question).function_call.as_function_call().unwrap();
        assert_eq!(call.call_id, "provider-one");
    }

    #[tokio::test]
    async fn test_confidentiality_violation_requests_policy_approval() {
        let guard = asks();
        guard.context(&Label::new(Integrity::Trusted, Confidentiality::Private));
        let (tool, seen) = restricted(json!({"max_allowed_confidentiality": "public"}));
        let question = guard.asks(&mut named(&tool, plain(), "one")).await;
        assert_eq!(count(&seen), 0);
        assert_eq!(told(&question), ["max_allowed_confidentiality"]);
        assert!(reason(&question).contains("PRIVATE"));
    }

    fn reason(question: &Content) -> &str {
        question.additional_properties["reason"].as_str().unwrap()
    }

    fn is_marked(call: &ToolCall) -> bool {
        call.metadata.json("user_approved_violation") == Some(&Value::Bool(true))
    }

    #[tokio::test]
    async fn test_policy_approved_replay_executes_tool() {
        let guard = asks();
        let session = untrusted_session(&guard, "s");
        let (tool, seen) = restricted(json!({}));
        let question = guard
            .asks(&mut within(&session, named(&tool, plain(), "one")))
            .await;
        assert_eq!(pending(&session), ["one"]);
        let mut call = approved(within(&session, named(&tool, plain(), "one")), &question);
        guard.run(&mut call).await.unwrap();
        assert!(is_marked(&call));
        assert_eq!(text(&output(&call)[0]), "result");
        assert_eq!(count(&seen), 1);
        assert_eq!(pending(&session).len(), 0);
    }

    #[tokio::test]
    async fn test_max_pending_approvals_accepts_positive_int() {
        let one = NonZeroUsize::MIN;
        let guard = Guard::new(
            PolicyEnforcer::new()
                .ask_person()
                .max_pending_approvals(one),
        );
        let session = untrusted_session(&guard, "s");
        let (tool, _) = restricted(json!({}));
        for id in ["one", "two"] {
            guard
                .asks(&mut within(&session, named(&tool, plain(), id)))
                .await;
        }
        assert_eq!(pending(&session), ["two"]);
    }

    #[tokio::test]
    async fn test_pending_policy_approvals_are_fifo_bounded_by_occurrence() {
        let two = NonZeroUsize::new(2).unwrap();
        let policy = PolicyEnforcer::new().ask_person().approval_lifetime(None);
        let guard = Guard::new(policy.max_pending_approvals(two));
        let session = untrusted_session(&guard, "fifo-policy-approvals");
        let (tool, seen) = restricted(json!({}));
        let ids = ["occurrence-0", "occurrence-1", "occurrence-2"];
        let mut questions = Vec::new();
        for id in ids {
            let mut call = within(&session, named(&tool, plain(), id));
            // The provider uses one id again and again.
            call.context.call_id = "reused-provider-call".to_owned();
            questions.push(guard.asks(&mut call).await);
        }
        assert_eq!(pending(&session), ["occurrence-1", "occurrence-2"]);
        let mut stale = within(&session, named(&tool, plain(), "occurrence-0"));
        stale.context.call_id = "reused-provider-call".to_owned();
        let question = guard.asks(&mut approved(stale, &questions[0])).await;
        assert_eq!(count(&seen), 0);
        assert_ne!(request(&question).id, "occurrence-0");
        let call = request(&question).function_call.as_function_call().unwrap();
        assert_eq!(call.id.as_deref(), Some("occurrence-0"));
        assert_eq!(pending(&session), ["occurrence-2", "occurrence-0"]);
    }

    #[tokio::test]
    async fn test_pending_policy_approval_ttl_is_deterministic_and_durable() {
        let clock = ManualClock::new();
        let policy = PolicyEnforcer::new()
            .ask_person()
            .clock(Arc::new(clock.clone()));
        let guard = Guard::new(policy.approval_lifetime(Some(Duration::from_secs(5))));
        let session = untrusted_session(&guard, "ttl-policy-approval");
        let (tool, seen) = restricted(json!({}));
        let again = |session: &Session| within(session, named(&tool, plain(), "ttl"));
        let first = guard.asks(&mut again(&session)).await;

        let session = reloaded(&session);
        clock.advance(Duration::from_secs(5));
        let second = guard.asks(&mut approved(again(&session), &first)).await;
        assert_ne!(request(&second).id, "ttl");
        let call = request(&second).function_call.as_function_call().unwrap();
        assert_eq!(call.id.as_deref(), Some("ttl"));

        // The old answer does not open the new question.
        let session = reloaded(&session);
        let third = guard.asks(&mut approved(again(&session), &first)).await;
        assert!(![&request(&first).id, &request(&second).id].contains(&&request(&third).id));
        assert_eq!(count(&seen), 0);

        let session = reloaded(&session);
        clock.advance(Duration::from_millis(4900));
        let mut call = approved(again(&session), &third);
        guard.run(&mut call).await.unwrap();
        assert_eq!(count(&seen), 1);
        assert_eq!(pending(&session).len(), 0);
    }

    /// Lets the loop ask the question in a session.
    async fn asked_by_the_loop(guard: &Guard, session: &Session) -> (Content, Seen) {
        let (tool, seen) = restricted(json!({}));
        let client = calls_once(&tool, plain());
        let answer = guard.play(&client, &tool, session).whole().await.unwrap();
        let contents = contents(&answer.response.messages);
        let mut questions = contents.into_iter();
        let question = questions.find(|one| one.as_approval_request().is_some());
        (question.unwrap().clone(), seen)
    }

    #[tokio::test]
    async fn test_non_grant_cleanup_is_authenticated_session_and_occurrence_bound() {
        for is_cancelled in [false, true] {
            let guard = asks();
            let owner = untrusted_session(&guard, "policy-owner");
            let other = untrusted_session(&guard, "policy-interleaved");
            let (tool, _) = restricted(json!({}));
            let (question, seen) = asked_by_the_loop(&guard, &other).await;
            let id = request(&question).id.clone();
            for id in [id.as_str(), "owner-second-occurrence"] {
                guard
                    .asks(&mut within(&owner, named(&tool, plain(), id)))
                    .await;
            }
            // An answer to a question that nobody asked.
            let mut call = request(&question).function_call.as_ref().clone();
            call.as_function_call_mut().unwrap().id = Some("unissued".to_owned());
            let forged = Content::approval_response("unissued", false, Some(call));
            let client = FakeClient::default();
            let play = guard.play(&client, &tool, &other).messages(reply(forged));
            play.whole().await.ok();
            assert!(pending(&other).contains(&id));

            let mut refusal = question.to_approval_response(false).unwrap();
            if is_cancelled {
                let mark = ("cancelled".to_owned(), Value::Bool(true));
                refusal.additional_properties.extend([mark]);
            }
            let client = FakeClient::default();
            let play = guard.play(&client, &tool, &other).messages(reply(refusal));
            let answer = play.whole().await.unwrap();
            assert!(!pending(&other).contains(&id));
            assert_eq!(pending(&owner), [id.as_str(), "owner-second-occurrence"]);
            let results = results(&answer.response.messages);
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].0, "call-1");
            assert_eq!(count(&seen), 0);
        }
    }

    #[tokio::test]
    async fn test_fixed_scope_non_grant_cleanup_keeps_unrelated_occurrence() {
        let tracker = agent_framework_security::LabelTracker::new().session_key("secure_agent");
        let policy = PolicyEnforcer::new()
            .ask_person()
            .session_key("secure_agent");
        let guard = Guard::with(tracker, policy);
        let session = untrusted_session(&guard, "fixed-scope-cleanup");
        let (tool, _) = restricted(json!({}));
        for id in ["target-occurrence", "unrelated-occurrence"] {
            guard
                .asks(&mut within(&session, named(&tool, plain(), id)))
                .await;
        }
        for middleware in guard.chain() {
            middleware.on_rejected(&session, &["target-occurrence"]);
        }
        assert_eq!(
            pending_below(&session, "secure_agent"),
            ["unrelated-occurrence"]
        );
        assert!(!session.contains("__agent_framework_fides_security__"));
    }

    #[tokio::test]
    async fn test_auto_invoke_passes_approval_response_to_middleware() {
        let seen = Arc::<Mutex<Vec<(bool, Option<String>)>>>::default();
        let calls = Arc::clone(&seen);
        let captures = from_fn(move |call: &mut ToolCall, next| {
            let id = call.request_id().map(str::to_owned);
            calls.lock().unwrap().push((call.is_approved(), id));
            Box::pin(async move { next.run(call).await })
        });
        let (tool, runs) = restricted(json!({}));
        let tool = tool.change(|spec| spec.needs_approval = true);
        let session = Session::with_id("s");
        let set = MiddlewareSet::new().with_tool(captures);
        let options = options(std::slice::from_ref(&tool));
        let play = |client: &_| {
            let play = Play::new(client, options.clone()).session(&session);
            play.middleware(set.clone())
        };
        let client = calls_once(&tool, plain());
        let answer = play(&client).whole().await.unwrap();
        let contents = contents(&answer.response.messages);
        let mut questions = contents.into_iter();
        let question = questions.find(|one| one.as_approval_request().is_some());
        let question = question.unwrap();
        let yes = question.to_approval_response(true).unwrap();
        play(&client).messages(reply(yes)).whole().await.unwrap();
        let expected = (true, Some(request(question).id.clone()));
        assert_eq!(*seen.lock().unwrap(), [expected]);
        assert_eq!(count(&runs), 1);
    }

    #[tokio::test]
    async fn test_policy_violation_approval_preserves_type_through_auto_invoke() {
        let guard = asks();
        let session = untrusted_session(&guard, "s");
        let (question, seen) = asked_by_the_loop(&guard, &session).await;
        let call = request(&question).function_call.as_function_call().unwrap();
        assert_eq!(call.call_id, "call-1");
        assert_eq!(call.id.as_ref(), Some(&request(&question).id));
        assert_eq!(told(&question), ["untrusted_context"]);
        assert_eq!(count(&seen), 0);
    }

    /// One question, one yes, and one run of the tool.
    async fn approve_once(guard: &Guard, call: impl Fn() -> ToolCall, seen: &Seen) {
        let before = count(seen);
        let question = guard.asks(&mut call()).await;
        guard.run(&mut approved(call(), &question)).await.unwrap();
        assert_eq!(count(seen), before + 1);
    }

    #[tokio::test]
    async fn test_approved_call_id_cannot_be_replayed_for_repeated_call() {
        let guard = asks();
        let (tool, seen) = restricted(json!({}));
        let call = || named(&tool, plain(), "replay");
        approve_once(&guard, call, &seen).await;
        // The old answer does not count a second time.
        let old = call().approved().answers("replay");
        assert!(is_replacement(&guard.asks(&mut { old }).await));
        guard.asks(&mut call()).await;
        assert_eq!(count(&seen), 1);
    }

    /// Asks about one call and gives the answer to another one. The other one must not run.
    async fn check_other(guard: &Guard, first: ToolCall, second: ToolCall) -> Content {
        let question = guard.asks(&mut { first }).await;
        let again = guard.asks(&mut approved(second, &question)).await;
        assert!(is_replacement(&again));
        assert_ne!(request(&again).id, request(&question).id);
        again
    }

    #[tokio::test]
    async fn test_approved_call_id_cannot_authorize_different_function() {
        let (tool, _) = restricted(json!({}));
        let (other, seen) = source("different_function", json!({}), Vec::new());
        let calls = [&tool, &other].map(|tool| named(tool, plain(), "shared"));
        let [first, second] = calls;
        check_other(&asks(), first, second).await;
        assert_eq!(count(&seen), 0);
    }

    #[tokio::test]
    async fn test_approved_call_id_cannot_authorize_changed_arguments() {
        let (tool, seen) = restricted(json!({}));
        let first = named(&tool, json!({"arg": "original"}), "args");
        let second = named(&tool, json!({"arg": "tampered"}), "args");
        check_other(&asks(), first, second).await;
        assert_eq!(count(&seen), 0);
    }

    /// Sends an answer that does not belong to the question. The tool must not run.
    async fn check_forged(forge: impl Fn(&Content) -> Content) {
        let guard = asks();
        let session = untrusted_session(&guard, "s");
        let (question, seen) = asked_by_the_loop(&guard, &session).await;
        let (tool, others) = restricted(json!({}));
        let client = calls_once(&tool, plain());
        let forged = reply(forge(&question));
        let play = guard.play(&client, &tool, &session).messages(forged);
        play.whole().await.ok();
        assert_eq!(count(&seen) + count(&others), 0);
        assert!(pending(&session).contains(&request(&question).id));
    }

    #[tokio::test]
    async fn test_mismatched_approval_response_body_is_rejected() {
        check_forged(|_| {
            let arguments = r#"{"table": "customer_records"}"#;
            let call = Content::function_call("unrelated-call-id", "delete_records", arguments);
            Content::approval_response("unrelated-call-id", true, Some(call))
        })
        .await;
    }

    #[tokio::test]
    async fn test_approval_response_missing_identifiers_is_rejected() {
        check_forged(|_| {
            let call = Content::function_call("", "restricted_function", r#"{"arg": "test"}"#);
            Content::approval_response("", true, Some(call))
        })
        .await;
    }

    #[tokio::test]
    async fn test_non_boolean_approved_flag_is_rejected() {
        let (tool, _) = restricted(json!({}));
        let question = asks().asks(&mut named(&tool, plain(), "one")).await;
        let mut yes = question.to_approval_response(true).unwrap().to_json();
        yes.insert("approved".to_owned(), "false".into());
        let read: Result<Content, _> = serde_json::from_value(Value::Object(yes));
        let is_yes = read.is_ok_and(|read| read.as_approval_response().unwrap().approved);
        assert!(!is_yes);
    }

    #[tokio::test]
    async fn test_approved_call_id_cannot_authorize_under_escalated_label() {
        let guard = asks();
        let (tool, seen) = restricted(json!({}));
        let call = || named(&tool, plain(), "label");
        let question = guard.asks(&mut call()).await;
        let mut label = label_for("user-a");
        label.integrity = Integrity::Untrusted;
        guard.context(&label);
        guard.asks(&mut approved(call(), &question)).await;
        assert_eq!(count(&seen), 0);
    }

    #[tokio::test]
    async fn test_approved_call_id_is_bound_to_session() {
        let guard = asks();
        let (tool, seen) = restricted(json!({}));
        let [first, second] = ["session-a", "session-b"].map(|id| {
            let session = untrusted_session(&guard, id);
            within(&session, named(&tool, plain(), "call"))
        });
        check_other(&guard, first, second).await;
        assert_eq!(count(&seen), 0);
    }

    #[tokio::test]
    async fn test_same_call_id_and_function_can_be_reapproved() {
        let guard = asks();
        let (tool, seen) = restricted(json!({}));
        for _ in 0..2 {
            approve_once(&guard, || named(&tool, plain(), "reused"), &seen).await;
        }
    }

    #[tokio::test]
    async fn test_multiple_violations_disclosed_in_single_approval() {
        let guard = asks();
        let session = Session::with_id("s");
        let scope = guard.tracker.scope(Some(&session));
        let label = untrusted(Confidentiality::Private);
        scope.set_context_label(&label).unwrap();
        let (tool, seen) = restricted(json!({"max_allowed_confidentiality": "public"}));
        let call = || within(&session, named(&tool, plain(), "both"));
        let question = guard.asks(&mut call()).await;
        let both = ["untrusted_context", "max_allowed_confidentiality"];
        assert_eq!(told(&question), both);
        guard.run(&mut approved(call(), &question)).await.unwrap();
        assert_eq!(count(&seen), 1);
        assert_eq!(pending(&session).len(), 0);
    }

    /// The program changed the policy of the tool between the question and the answer.
    async fn check_other_policy(label: &Label, policies: [Value; 2]) -> [Content; 2] {
        let guard = Guard::new(PolicyEnforcer::new().ask_person());
        guard.context(label);
        let [first, second] = policies.map(restricted);
        let question = guard.asks(&mut named(&first.0, plain(), "drift")).await;
        let call = named(&second.0, plain(), "drift");
        let again = guard.asks(&mut approved(call, &question)).await;
        assert_eq!(count(&second.1), 0);
        [question, again]
    }

    #[tokio::test]
    async fn test_replay_with_new_violation_set_requires_fresh_approval() {
        let label = untrusted(Confidentiality::Private);
        let policies = [json!({}), json!({"max_allowed_confidentiality": "public"})];
        let [first, second] = check_other_policy(&label, policies).await;
        assert_eq!(told(&first), ["untrusted_context"]);
        assert!(!first.additional_properties.contains_key("violations"));
        let both = ["untrusted_context", "max_allowed_confidentiality"];
        assert_eq!(told(&second), both);
    }

    #[tokio::test]
    async fn test_replay_same_violation_type_worse_risk_requires_fresh_approval() {
        let policies = ["private", "public"];
        let policies = policies.map(|limit| json!({"max_allowed_confidentiality": limit}));
        let [first, second] = check_other_policy(&label_for("user-a"), policies).await;
        assert_eq!(told(&first), ["max_allowed_confidentiality"]);
        assert!(reason(&first).contains("PRIVATE"));
        assert!(reason(&second).contains("PUBLIC"));
    }

    fn destination(principals: &Value) -> Value {
        json!({"max_allowed_confidentiality": "user_identity", PRINCIPALS: principals})
    }

    #[tokio::test]
    async fn test_approval_for_one_principal_cannot_authorize_another() {
        let guard = asks();
        guard.context(&label_for("user-a"));
        let (tool, seen) = restricted(destination(&person("user-c")));
        let call = || named(&tool, plain(), "principal");
        let question = guard.asks(&mut call()).await;
        guard.context(&label_for("user-b"));
        let again = guard.asks(&mut approved(call(), &question)).await;
        assert!(is_replacement(&again));
        assert_eq!(count(&seen), 0);
    }

    #[tokio::test]
    async fn test_approval_is_bound_to_destination_principals() {
        let policies = ["user-b", "user-c"].map(|user| destination(&person(user)));
        let [_, again] = check_other_policy(&label_for("user-a"), policies).await;
        assert!(is_replacement(&again));
    }

    #[tokio::test]
    async fn test_malformed_principals_cannot_create_approval_authority() {
        let nobody = Label::new(Integrity::Trusted, Confidentiality::UserIdentity);
        let malformed = json!({"tenant_id": "tenant-a", "user_id": "user-b"});
        let cases = [(nobody, person("user-b")), (label_for("user-a"), malformed)];
        for (label, principals) in cases {
            let guard = asks();
            guard.context(&label);
            let (tool, seen) = restricted(destination(&principals));
            let answer = guard.blocks(&mut named(&tool, plain(), "one")).await;
            assert_eq!(answer["violation_type"], "unsafe_approval_binding");
            assert_eq!(count(&seen), 0);
        }
    }

    #[tokio::test]
    async fn test_legacy_user_identity_violation_with_approval_does_not_execute_tool() {
        let guard = Guard::hiding(PolicyEnforcer::new().ask_person());
        let policy = json!({"source_integrity": "trusted", "confidentiality": "user_identity"});
        let (reads, _) = source("reads_user_identity", policy, vec![Content::text("secret")]);
        guard
            .run(&mut named(&reads, json!({}), "read"))
            .await
            .unwrap();
        let (tool, seen) = restricted(json!({"max_allowed_confidentiality": "private"}));
        let answer = guard
            .blocks(&mut named(&tool, json!({"value": "x"}), "send"))
            .await;
        assert_eq!(answer["violation_type"], "unsafe_approval_binding");
        assert_eq!(count(&seen), 0);
    }
}
