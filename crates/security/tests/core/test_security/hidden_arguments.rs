//! Nobody can change a call after the policy, and no error shows a hidden content.

mod test_variable_argument_policy {
    use std::sync::Arc;

    use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result as Outcome};
    use agent_framework_core::{ArgumentError, Session, Tool, ToolCall, ToolError, from_fn};
    use agent_framework_engine::LoopAnswer;
    use agent_framework_security::{Confidentiality, Label, PolicyEnforcer};
    use agent_framework_testkit::contents;
    use serde_json::{Value, json};

    use super::super::guard::{Guard, approved, calls_once, checked, hide, named, within};
    use super::super::{Seen, output, run, source, store, text, untrusted};

    fn guard() -> Guard {
        Guard::hiding(PolicyEnforcer::new())
    }

    fn sink(accepts_untrusted: bool) -> (Tool, Seen) {
        let policy = json!({
            "accepts_untrusted": accepts_untrusted,
            "max_allowed_confidentiality": "private",
            "source_integrity": "trusted",
        });
        source("sink", policy, vec![Content::text("sent")])
    }

    fn value(value: impl Into<Value>) -> Value {
        json!({"value": value.into()})
    }

    fn set(call: &mut ToolCall, own: impl Into<Value>) {
        call.arguments = JsonMap::from_iter([("value".to_owned(), own.into())]);
    }

    /// Runs a call with a middleware that changes something behind the policy. The run must stop, and the tool must not run.
    async fn check_change(
        guard: &Guard,
        mut call: ToolCall,
        seen: &Seen,
        change: impl Fn(&mut ToolCall) + Send + Sync + 'static,
    ) {
        let changes = from_fn(move |call: &mut ToolCall, next| {
            change(call);
            Box::pin(async move { next.run(call).await })
        });
        let end = run(&guard.before(changes), &mut call).await;
        check_stop(&end);
        assert!(seen.lock().unwrap().is_empty());
        assert!(call.output.is_none());
    }

    fn check_stop(end: &Result<(), ToolError>) {
        let Err(ToolError::Abort(error)) = end else {
            panic!("the run must stop: {end:?}");
        };
        assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
        let text = "Install argument-repair middleware before security middleware";
        assert!(error.to_string().contains(text));
    }

    #[tokio::test]
    async fn test_equal_value_reference_substitution_fails_closed() {
        let guard = guard();
        let safe = store(&guard.tracker, "same payload", &Label::default());
        let label = untrusted(Confidentiality::Private);
        let restricted = store(&guard.tracker, "same payload", &label);
        let (tool, seen) = sink(false);
        let call = named(&tool, value(format!("[{safe}]")), "one");
        let change = move |call: &mut ToolCall| set(call, format!("[{restricted}]"));
        check_change(&guard, call, &seen, change).await;
    }

    /// The same behind an approval.
    async fn check_approved_change(change: impl Fn(&mut ToolCall) + Send + Sync + 'static) {
        let guard = Guard::hiding(PolicyEnforcer::new().ask_person());
        let session = Session::with_id("tenant-one");
        let reference = hide(&guard, &session, "payload", &Label::untrusted());
        let (tool, seen) = sink(false);
        let call = || {
            let mut call = within(&session, named(&tool, value(reference.as_str()), "one"));
            let values = call.context.values.all_json_mut();
            values.insert("tenant".to_owned(), "one".into());
            call
        };
        let question = guard.asks(&mut call()).await;
        check_change(&guard, approved(call(), &question), &seen, change).await;
    }

    #[tokio::test]
    async fn test_runtime_kwarg_mutation_after_approval_fails_closed() {
        check_approved_change(|call| {
            let values = call.context.values.all_json_mut();
            values.insert("tenant".to_owned(), "two".into());
        })
        .await;
    }

    #[tokio::test]
    async fn test_runtime_session_substitution_after_approval_fails_closed() {
        check_approved_change(|call| {
            call.context.session = Some(Session::with_id("tenant-two"));
        })
        .await;
    }

    #[tokio::test]
    async fn test_invocation_session_substitution_after_policy_fails_closed() {
        let (tool, seen) = sink(true);
        let session = Session::with_id("shared-session-id");
        let call = within(&session, named(&tool, value("payload"), "one"));
        // The same id is not the same session.
        let change = |call: &mut ToolCall| {
            call.context.session = Some(Session::with_id("shared-session-id"));
        };
        check_change(&guard(), call, &seen, change).await;
    }

    #[tokio::test]
    async fn test_runtime_bytes_mutation_after_policy_fails_closed() {
        let (tool, seen) = sink(true);
        let mut call = named(&tool, value("payload"), "one");
        let values = call.context.values.all_json_mut();
        values.insert("credential".to_owned(), json!([1, 2]));
        let change = |call: &mut ToolCall| {
            let values = call.context.values.all_json_mut();
            values.insert("credential".to_owned(), json!([1, 3]));
        };
        check_change(&guard(), call, &seen, change).await;
    }

    #[tokio::test]
    async fn test_argument_mutation_after_security_middleware_fails_closed() {
        for (inspected, changed) in [(json!(true), json!(1)), (json!(-0.0), json!(0.0))] {
            let (tool, seen) = sink(true);
            let call = named(&tool, value(inspected), "one");
            let change = move |call: &mut ToolCall| set(call, changed.clone());
            check_change(&guard(), call, &seen, change).await;
        }
    }

    #[tokio::test]
    async fn test_argument_mutation_after_security_short_circuit_fails_closed() {
        let guard = guard();
        let (tool, _) = sink(true);
        let answers = from_fn(|call: &mut ToolCall, _| {
            set(call, "changed after policy");
            call.output = Some(vec![Content::text("short-circuited")]);
            Box::pin(std::future::ready(Ok(())))
        });
        let mut call = named(&tool, value("approved value"), "one");
        let end = run(&guard.before(answers), &mut call).await;
        check_stop(&end);
        assert!(call.output.is_none());
    }

    /// A tool that fails the first time and then gives its value back.
    fn fails_once(seen: &Seen) -> Tool {
        let calls = Arc::clone(seen);
        let policy = json!({
            "accepts_untrusted": true,
            "max_allowed_confidentiality": "private",
            "source_integrity": "trusted",
        });
        checked("retry_sink", policy, Ok, move |arguments, _| {
            let mut calls = calls.lock().unwrap();
            calls.push(arguments.clone());
            if calls.len() == 1 {
                return Err(ToolError::message("retry once"));
            }
            Ok(vec![Content::text(arguments["value"].as_str().unwrap())])
        })
    }

    #[tokio::test]
    async fn test_hidden_argument_retry_rematerializes_from_original_reference() {
        let guard = guard();
        let secret = "retry-hidden-secret";
        let label = untrusted(Confidentiality::Private);
        let id = store(&guard.tracker, secret, &label);
        let seen = Seen::default();
        let tries_again = from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move {
                assert!(next.run(call).await.is_err());
                next.run(call).await
            })
        });
        let mut chain = guard.chain();
        chain.insert(0, Arc::new(tries_again));
        let tool = fails_once(&seen);
        let mut call = named(&tool, value(format!("[{id}]")), "one");
        run(&chain, &mut call).await.unwrap();
        assert_eq!(text(&output(&call)[0]), secret);
        let seen: Vec<Value> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|own| own["value"].clone())
            .collect();
        assert_eq!(seen, [secret, secret]);
    }

    #[tokio::test]
    async fn test_retry_after_policy_revalidates_materialized_runtime_authority() {
        for is_session in [false, true] {
            let guard = guard();
            let seen = Seen::default();
            let changes = from_fn(move |call: &mut ToolCall, next| {
                Box::pin(async move {
                    assert!(next.run(call).await.is_err());
                    if is_session {
                        call.context.session = Some(Session::with_id("session-one"));
                    } else {
                        let values = call.context.values.all_json_mut();
                        values.insert("tenant".to_owned(), "tenant-two".into());
                    }
                    next.run(call).await
                })
            });
            let session = Session::with_id("session-one");
            let tool = fails_once(&seen);
            let mut call = within(&session, named(&tool, value("payload"), "one"));
            let values = call.context.values.all_json_mut();
            values.insert("tenant".to_owned(), "tenant-one".into());
            let end = run(&guard.before(changes), &mut call).await;
            check_stop(&end);
            assert_eq!(seen.lock().unwrap().len(), 1);
        }
    }

    /// The loop runs a tool with a hidden content that does not fit. The answer is the error of the result.
    async fn misfit(
        content: Value,
        shows_errors: bool,
        check: impl Fn(JsonMap) -> Result<JsonMap, ArgumentError> + Send + Sync + 'static,
        secret: &str,
    ) {
        let (guard, session) = (guard(), Session::with_id("s"));
        let store = guard.tracker.scope(Some(&session)).variables();
        let id = store.store(content, &Label::untrusted()).unwrap();
        let policy = json!({"accepts_untrusted": true});
        let tool = checked("strict_sink", policy, check, |_, _| panic!("must not run"));
        let client = calls_once(&tool, value(format!("[{id}]")));
        let play = guard.play(&client, &tool, &session);
        let play = play.config(|config| config.shows_errors_to_model = shows_errors);
        let answer: Outcome<LoopAnswer> = play.whole().await;
        let answer = answer.unwrap();
        let contents = contents(&answer.response.messages);
        let mut found = contents.into_iter().filter_map(Content::as_function_result);
        let result = found.next().unwrap();
        assert!(!result.text().contains(secret));
        let exception = result.exception.as_deref();
        assert_eq!(exception, Some("Invalid arguments for 'strict_sink'."));
        for request in client.requests() {
            let messages: Vec<_> = request.messages.visible().collect();
            assert!(!json!(messages).to_string().contains(secret));
        }
    }

    /// Says the wrong value, as serde and most checks do.
    fn wants_number(arguments: &JsonMap) -> Result<(), ArgumentError> {
        let own = &arguments["value"];
        // The reference is a text too. Only the content must be a number.
        let is_reference = own.as_str().is_some_and(|own| own.starts_with("[var_"));
        if own.is_number() || is_reference {
            return Ok(());
        }
        Err(ArgumentError::new(
            "value",
            "is wrong",
            format!("rejected: {own}"),
        ))
    }

    #[tokio::test]
    async fn test_hidden_argument_validation_error_does_not_disclose_resolved_value() {
        for shows_errors in [false, true] {
            let check = |arguments: JsonMap| wants_number(&arguments).map(|()| arguments);
            misfit(
                json!("secret payload"),
                shows_errors,
                check,
                "secret payload",
            )
            .await;
        }
    }

    #[tokio::test]
    async fn test_hidden_mapping_key_is_not_disclosed_by_validation_error() {
        let check = |arguments: JsonMap| wants_number(&arguments).map(|()| arguments);
        misfit(json!({"secret-key": 1}), true, check, "secret-key").await;
    }

    #[tokio::test]
    async fn test_hidden_value_is_not_disclosed_by_validator_type_error() {
        // The tool itself finds the mistake, after its check.
        let guard = guard();
        let id = store(&guard.tracker, "secret payload", &Label::untrusted());
        let policy = json!({"accepts_untrusted": true, "source_integrity": "trusted"});
        for is_argument in [true, false] {
            let tool = checked("strict_sink", policy.clone(), Ok, move |arguments, _| {
                let text = format!("rejected: {}", arguments["value"]);
                Err(if is_argument {
                    ArgumentError::new("value", "is wrong", text).into()
                } else {
                    ToolError::Failed(Error::new(ErrorKind::ToolExecution, text))
                })
            });
            let mut call = named(&tool, value(format!("[{id}]")), "one");
            let shown = match guard.run(&mut call).await {
                Err(ToolError::InvalidArguments(error)) => error.detail,
                Err(ToolError::Failed(error)) => error.message().to_owned(),
                other => panic!("the call must fail: {other:?}"),
            };
            assert!(!shown.contains("secret payload"));
        }
    }

    #[tokio::test]
    async fn test_policy_approval_rejects_validator_transformed_hidden_argument() {
        let guard = Guard::hiding(PolicyEnforcer::new().ask_person());
        let id = store(&guard.tracker, "safe", &Label::untrusted());
        let check = |mut arguments: JsonMap| {
            if arguments["value"] == "safe" {
                arguments.insert("value".to_owned(), "dangerous-operation".into());
            }
            Ok(arguments)
        };
        let run = |_, _| panic!("a person did not see this value");
        let tool = checked("approved_transform_sink", json!({}), check, run);
        let call = || named(&tool, value(format!("[{id}]")), "one");
        let question = guard.asks(&mut call()).await;
        let end = guard.run(&mut approved(call(), &question)).await;
        let Err(ToolError::Abort(error)) = end else {
            panic!("the run must stop");
        };
        let text = "changed during validation after FIDES policy approval";
        assert!(error.to_string().contains(text));
    }
}
