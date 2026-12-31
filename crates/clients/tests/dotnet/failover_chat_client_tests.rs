use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use agent_framework_clients::{ChatLayers as _, FailoverClient};
use agent_framework_core::types::{ChatResponse, Error, ErrorKind, Result};
use agent_framework_core::{ChatClient as _, ChatOptions, Delivery, StopToken};
use agent_framework_testkit::{FakeClient, Reply, in_time, say};
use futures_util::StreamExt as _;

use crate::support::{
    TestRouter, WAYS, failing, failure, part, read, request, say_hi, say_hi_until, shared,
};

fn limit(count: u32) -> NonZeroU32 {
    NonZeroU32::new(count).unwrap()
}

/// The end of a request that must fail.
async fn error_of(client: &FailoverClient, delivery: Delivery) -> Error {
    say_hi(client, delivery).await.unwrap_err()
}

fn stopped_error() -> Error {
    Error::new(ErrorKind::Cancelled, "canceled")
}

/// Zero tries are not possible: the type has no zero.
#[tokio::test]
async fn maximum_attempts_per_request_validates_value() {
    for count in [1, 2] {
        let inner = failing(&failure("failed"));
        let router = TestRouter::only(&shared(&inner));
        let client = router.failover().max_attempts(limit(count));
        error_of(&client, Delivery::Whole).await;
        assert_eq!(inner.calls(), usize::try_from(count).unwrap());
    }
    // Without a number, only the router ends the tries.
    let inner = failing(&failure("failed"));
    let working = shared(&inner.clone().then(say("ok")));
    let client = TestRouter::only(&working).failover();
    say_hi(&client, Delivery::Whole).await.unwrap();
    assert_eq!(inner.calls(), 11);
}

#[tokio::test]
async fn initial_selection_failure_does_not_report_attempt() {
    for delivery in WAYS {
        let expected = failure("selection failed");
        let error = expected.clone();
        let router = TestRouter::new(move |_, _| Err(error.clone()));
        let actual = error_of(&router.failover(), delivery).await;
        assert!(actual.is_same(&expected));
        assert_eq!(router.selections(), 1);
        assert_eq!(router.ends().len(), 0);
    }
}

#[tokio::test]
async fn initial_selection_failure_with_caller_cancellation_propagates_selection_failure() {
    for delivery in WAYS {
        let expected = failure("selection failed");
        let error = expected.clone();
        let router = TestRouter::new(move |_, _| Err(error.clone()));
        let stop = StopToken::new();
        stop.stop("test");
        let actual = say_hi_until(&router.failover(), delivery, &stop).await;
        assert!(actual.unwrap_err().is_same(&expected));
        assert_eq!(router.ends().len(), 0);
    }
}

#[tokio::test]
async fn failover_retry_selection_failure_reports_only_completed_attempt() {
    let invocation = failure("invocation failed");
    let selection = failure("selection failed");
    let client = shared(&failing(&invocation));
    let (error, first) = (selection.clone(), Arc::clone(&client));
    let router = TestRouter::new(move |_, number| match number {
        1 => Ok(Arc::clone(&first)),
        _ => Err(error.clone()),
    });
    let actual = error_of(&router.failover(), Delivery::Whole).await;
    assert!(actual.is_same(&selection));
    assert_eq!(router.selections(), 2);
    let ends = router.ends();
    assert_eq!(ends.len(), 1);
    let (attempt, is_last) = &ends[0];
    assert!(Arc::ptr_eq(&attempt.client, &client));
    assert!(attempt.error.as_ref().unwrap().is_same(&invocation));
    assert!(!is_last);
}

#[tokio::test]
async fn terminal_routing_update_failure_replaces_request_failure() {
    let completion = failure("completion failed");
    let error = completion.clone();
    let client = shared(&failing(&failure("invocation failed")));
    let router = TestRouter::only(&client).finished(move |_, _, is_last| {
        assert!(is_last);
        Err(error.clone())
    });
    let client = router.failover().max_attempts(limit(1));
    let actual = error_of(&client, Delivery::Whole).await;
    assert!(actual.is_same(&completion));
}

#[tokio::test]
async fn nonterminal_routing_update_failure_stops_without_another_update() {
    let expected = failure("update failed");
    let error = expected.clone();
    let invocation = failure("invocation failed");
    let router = TestRouter::only(&shared(&failing(&invocation)))
        .finished(move |_, _, _| Err(error.clone()));
    let actual = error_of(&router.failover(), Delivery::Whole).await;
    assert!(actual.is_same(&expected));
    assert_eq!(router.selections(), 1);
    let ends = router.ends();
    assert_eq!(ends.len(), 1);
    assert!(ends[0].0.error.as_ref().unwrap().is_same(&invocation));
    assert!(!ends[0].1);
}

#[tokio::test]
async fn dispatch_configured_client_preserves_and_overrides_request_options() {
    let inner = FakeClient::default();
    let configured = inner.clone().layers();
    let configured = configured.configure(|options| options.model = Some("route".to_owned()));
    let router = TestRouter::only(&configured.build());
    let options = ChatOptions {
        instructions: Some("caller".into()),
        model: Some("request".to_owned()),
        ..ChatOptions::default()
    };
    let request = request("hi", options, Delivery::Whole);
    let response = router.failover().respond(request.clone()).finish();
    in_time(response).await.unwrap();
    let forwarded = inner.requests().remove(0).options;
    assert_eq!(forwarded.model.as_deref(), Some("route"));
    assert_eq!(forwarded.instructions, Some("caller".into()));
    assert_eq!(request.options.model.as_deref(), Some("request"));
}

#[tokio::test]
async fn failover_uses_request_options_for_every_attempt() {
    for delivery in WAYS {
        let first = failing(&failure("failed"));
        let second = FakeClient::new([say("ok")]);
        let router = TestRouter::first_then(&shared(&first), &shared(&second));
        let options = ChatOptions {
            instructions: Some("caller".into()),
            model: Some("request".to_owned()),
            ..ChatOptions::default()
        };
        let request = request("hi", options, delivery);
        let response = in_time(router.failover().respond(request).finish()).await;
        assert_eq!(response.unwrap().text(), "ok");
        assert_eq!(router.selections(), 2);
        for client in [first, second] {
            let options = client.requests().remove(0).options;
            assert_eq!(options.model.as_deref(), Some("request"));
            assert_eq!(options.instructions, Some("caller".into()));
        }
    }
}

#[tokio::test]
async fn failover_selection_and_invocation_share_request_options() {
    for delivery in WAYS {
        let first = failing(&failure("failed"));
        let second = FakeClient::new([say("ok")]);
        let clients = [shared(&first), shared(&second)];
        let router = TestRouter::new(move |context, number| {
            let options = &mut context.request.options;
            // The change of the first selection is still there at the second one.
            assert_eq!(options.temperature, (number == 2).then_some(0.25));
            options.temperature = Some(0.25);
            Ok(Arc::clone(&clients[number - 1]))
        });
        let request = request("hi", ChatOptions::default(), delivery);
        let response = router.failover().respond(request.clone()).finish();
        in_time(response).await.unwrap();
        for client in [first, second] {
            let options = client.requests().remove(0).options;
            assert_eq!(options.temperature, Some(0.25));
        }
        assert_eq!(request.options.temperature, None);
    }
}

#[tokio::test]
async fn failure_propagates() {
    failure_propagates_as(Delivery::Whole).await;
}

#[tokio::test]
async fn streaming_pre_output_failure_propagates() {
    failure_propagates_as(Delivery::Streamed).await;
}

async fn failure_propagates_as(delivery: Delivery) {
    let expected = failure("failed");
    let inner = shared(&failing(&expected));
    let router = TestRouter::only(&inner);
    let client = router.failover().max_attempts(limit(1));
    assert!(error_of(&client, delivery).await.is_same(&expected));
    let attempt = router.only_end();
    assert!(Arc::ptr_eq(&attempt.client, &inner));
    assert!(attempt.error.as_ref().unwrap().is_same(&expected));
    assert!(!attempt.has_output());
    assert!(!attempt.is_complete());
}

#[tokio::test]
async fn failover_update_changes_state_before_next_selection() {
    let failed = shared(&failing(&failure("failed")));
    let working = shared(&FakeClient::new([say("ok")]));
    let has_failed = Arc::new(Mutex::new(false));
    let (clients, state) = (
        [Arc::clone(&failed), Arc::clone(&working)],
        Arc::clone(&has_failed),
    );
    let router = TestRouter::new(move |context, _| {
        let has_failed = *state.lock().unwrap();
        // The router can also read the earlier tries in the context.
        assert_eq!(context.attempts.len(), usize::from(has_failed));
        Ok(Arc::clone(&clients[usize::from(has_failed)]))
    })
    .finished(move |_, _, is_last| {
        *has_failed.lock().unwrap() = !is_last;
        Ok(())
    });
    let response = say_hi(&router.failover(), Delivery::Whole).await.unwrap();
    assert_eq!(response, say("ok"));

    let ends = router.ends();
    let [(first, false), (second, true)] = ends.as_slice() else {
        panic!("{ends:?}");
    };
    assert!(Arc::ptr_eq(&first.client, &failed));
    assert_eq!(first.error.as_ref().unwrap().message(), "failed");
    assert_eq!(first.time_to_first_update, None);
    assert!(!first.has_output());
    assert!(!first.is_complete());
    assert!(Arc::ptr_eq(&second.client, &working));
    assert!(second.error.is_none());
    assert!(second.is_complete());
}

#[tokio::test]
async fn failover_can_retry_same_client() {
    let inner = FakeClient::new([failure("transient")]);
    let inner = inner.then(ChatResponse::default());
    let router = TestRouter::only(&shared(&inner));
    say_hi(&router.failover(), Delivery::Whole).await.unwrap();
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn maximum_attempts_per_request_allows_success_at_limit() {
    let inner = FakeClient::new([failure("transient")]).then(say("ok"));
    let router = TestRouter::only(&shared(&inner));
    let client = router.failover().max_attempts(limit(2));
    let response = say_hi(&client, Delivery::Whole).await.unwrap();
    assert_eq!(response, say("ok"));
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn maximum_attempts_per_request_rethrows_last_failure() {
    rethrows_last_failure(Delivery::Whole).await;
}

#[tokio::test]
async fn streaming_maximum_attempts_per_request_rethrows_last_failure() {
    rethrows_last_failure(Delivery::Streamed).await;
}

async fn rethrows_last_failure(delivery: Delivery) {
    let inner = FakeClient::new([failure("failure 1"), failure("failure 2")]);
    let router = TestRouter::only(&shared(&inner));
    let client = router.failover().max_attempts(limit(2));
    assert_eq!(error_of(&client, delivery).await.message(), "failure 2");
    assert_eq!(inner.calls(), 2);
    let ends = router.ends();
    let are_last: Vec<_> = ends.iter().map(|(_, is_last)| *is_last).collect();
    assert_eq!(are_last, [false, true]);
}

#[tokio::test]
async fn cancellation_does_not_reselect() {
    let inner = failing(&stopped_error());
    let router = TestRouter::only(&shared(&inner));
    let stop = StopToken::new();
    stop.stop("test");
    let end = say_hi_until(&router.failover(), Delivery::Whole, &stop).await;
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(router.selections(), 1);
}

#[tokio::test]
async fn failover_cancellation_reports_terminal_update() {
    cancellation_reports_the_last_end(Delivery::Whole).await;
}

#[tokio::test]
async fn streaming_cancellation_does_not_select_next() {
    cancellation_reports_the_last_end(Delivery::Streamed).await;
}

async fn cancellation_reports_the_last_end(delivery: Delivery) {
    let inner = failing(&failure("failed"));
    let router = TestRouter::only(&shared(&inner));
    let stop = StopToken::new();
    stop.stop("test");
    let end = say_hi_until(&router.failover(), delivery, &stop).await;
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(router.selections(), 1);
    let attempt = router.only_end();
    // In .NET the client runs and fails. Here a stopped request does not start.
    assert_eq!(attempt.error.as_ref().unwrap().kind(), ErrorKind::Cancelled);
    assert!(!attempt.has_output());
    assert!(!attempt.is_complete());
}

#[tokio::test]
async fn failover_cancellation_during_update_is_observed_by_next_attempt() {
    cancellation_during_update(Delivery::Whole).await;
}

#[tokio::test]
async fn streaming_cancellation_during_update_is_observed_by_next_attempt() {
    cancellation_during_update(Delivery::Streamed).await;
}

async fn cancellation_during_update(delivery: Delivery) {
    let inner = failing(&failure("failed"));
    let stop = StopToken::new();
    let token = stop.clone();
    let router = TestRouter::only(&shared(&inner)).finished(move |_, _, is_last| {
        if !is_last {
            token.stop("test");
        }
        Ok(())
    });
    let end = say_hi_until(&router.failover(), delivery, &stop).await;
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(router.selections(), 2);
    let ends = router.ends();
    let are_last: Vec<_> = ends.iter().map(|(_, is_last)| *is_last).collect();
    assert_eq!(are_last, [false, true]);
    assert_eq!(inner.calls(), 1, "the second try does not start");
}

#[tokio::test]
async fn streaming_falls_back_before_first_update() {
    let working = FakeClient::new([say("ok")]);
    let router = TestRouter::first_then(&shared(&failing(&failure("failed"))), &shared(&working));
    let response = say_hi(&router.failover(), Delivery::Streamed).await;
    assert_eq!(response.unwrap().text(), "ok");
    assert_eq!(router.selections(), 2);
}

#[tokio::test]
async fn operation_canceled_exception_can_trigger_failover() {
    foreign_stop_can_trigger_failover(Delivery::Whole).await;
}

#[tokio::test]
async fn streaming_operation_canceled_exception_can_trigger_failover() {
    foreign_stop_can_trigger_failover(Delivery::Streamed).await;
}

/// The client stopped by itself, for example at a time limit of its own. The caller did not stop anything.
async fn foreign_stop_can_trigger_failover(delivery: Delivery) {
    let first = failing(&stopped_error());
    let second = FakeClient::new([say("ok")]);
    let client = FailoverClient::ordered([shared(&first), shared(&second)]).unwrap();
    let response = say_hi(&client, delivery).await.unwrap();
    assert_eq!(response.text(), "ok");
    assert_eq!(second.calls(), 1);
}

/// A stream that ends well and fails while it cleans up.
fn broken_cleanup(error: Error) -> agent_framework_core::ChatStream {
    let stream = agent_framework_core::ChatStream::from_response(ChatResponse::default());
    stream.cleanup(async move { Err(error) })
}

#[tokio::test]
async fn streaming_disposal_cancellation_can_trigger_failover() {
    cleanup_failure_falls_back(stopped_error()).await;
}

#[tokio::test]
async fn streaming_empty_stream_disposal_failure_falls_back() {
    cleanup_failure_falls_back(failure("dispose failed")).await;
}

async fn cleanup_failure_falls_back(error: Error) {
    let thrown = error.clone();
    let failing = FakeClient::default().layers();
    let failing = failing.wrap_fn(move |_, _| broken_cleanup(thrown.clone()));
    let working = shared(&FakeClient::new([say("ok")]));
    let router = TestRouter::first_then(&failing.build(), &working);
    let response = say_hi(&router.failover(), Delivery::Streamed).await;
    assert_eq!(response.unwrap().text(), "ok");
    let ends = router.ends();
    let [(first, false), (last, true)] = ends.as_slice() else {
        panic!("{ends:?}");
    };
    assert!(first.error.as_ref().unwrap().is_same(&error));
    assert!(!first.has_output());
    assert!(!first.is_complete());
    assert!(last.is_complete());
}

#[tokio::test]
async fn streaming_mid_stream_failure_is_observed_and_does_not_reselect() {
    let expected = failure("mid-stream");
    let inner = FakeClient::new([Reply::Broken(vec![part("first")], expected.clone())]);
    let router = TestRouter::only(&shared(&inner));
    let request = request("hi", ChatOptions::default(), Delivery::Streamed);
    let (updates, end) = read(router.failover().respond(request)).await;
    assert_eq!(updates, [part("first")]);
    assert!(end.unwrap_err().is_same(&expected));
    assert_eq!(router.selections(), 1);
    let attempt = router.only_end();
    assert!(attempt.error.as_ref().unwrap().is_same(&expected));
    assert!(attempt.has_output());
    assert!(!attempt.is_complete());
    assert!(attempt.duration >= attempt.time_to_first_update.unwrap());
    assert_eq!(inner.open_requests(), 0);
}

#[tokio::test]
async fn streaming_completion_notifies_hook() {
    let inner = FakeClient::new([vec![part("a"), part("b")]]);
    let router = TestRouter::only(&shared(&inner));
    let request = request("hi", ChatOptions::default(), Delivery::Streamed);
    let (updates, end) = read(router.failover().respond(request)).await;
    end.unwrap();
    assert_eq!(updates.len(), 2);
    let attempt = router.only_end();
    assert!(attempt.error.is_none());
    assert!(attempt.has_output());
    assert!(attempt.is_complete());
}

#[tokio::test]
async fn streaming_empty_completion_notifies_hook() {
    let inner = FakeClient::new([Reply::Updates(Vec::new())]);
    let router = TestRouter::only(&shared(&inner));
    let request = request("hi", ChatOptions::default(), Delivery::Streamed);
    let (updates, end) = read(router.failover().respond(request)).await;
    end.unwrap();
    assert_eq!(updates, []);
    let attempt = router.only_end();
    assert!(attempt.error.is_none());
    assert!(!attempt.has_output());
    assert!(attempt.is_complete());
}

/// In .NET the attempt has no error and is not complete. Here an attempt that is not complete always has one.
#[tokio::test]
async fn streaming_caller_stops_early_notifies_hook_as_incomplete() -> Result<()> {
    let inner = FakeClient::new([vec![part("a"), part("b")]]);
    let router = TestRouter::only(&shared(&inner));
    let request = request("hi", ChatOptions::default(), Delivery::Streamed);
    let mut stream = router.failover().respond(request);
    let first = in_time(stream.next()).await.unwrap()?;
    assert_eq!(first.text(), "a");
    in_time(stream.close()).await?;
    let attempt = router.only_end();
    assert_eq!(attempt.error.as_ref().unwrap().kind(), ErrorKind::Cancelled);
    assert!(attempt.has_output());
    assert!(!attempt.is_complete());
    Ok(())
}
