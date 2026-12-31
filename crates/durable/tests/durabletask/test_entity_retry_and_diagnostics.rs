//! When a turn asks the service again, which messages it took, and what a caller may read about a failure.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, ErrorKind, Result};
use agent_framework_core::{
    AgentContext, BoxFuture, History, Middleware, MiddlewareFuture, MiddlewareSet, Next,
};
use agent_framework_durable::{TurnInfo, TurnListener};
use agent_framework_testkit::{FakeClient, Logs, Reply, say};
use serde_json::{Value, json};

use crate::host::{Host, Plain, chat};
use crate::service::{
    OnlyB, Probe, builder, check_failed, durable, host, kept, missing_parent, refuse, request,
    storing, taken,
};

const FIRST: &str = "first observed refusal";
const PRIVATE: &str = "private-model-output-sentinel-4926";

fn is_schema() -> Value {
    json!({"__response_schema_type__": "json_schema", "name": "answer", "schema": {"type": "object"}})
}

#[tokio::test(start_paused = true)]
async fn test_real_core_refusal_retries_only_unchanged_invocation() {
    // In Python a client can also change the input and the options of the caller. Here it has its own copy.
    for mutation in ["unchanged", "session", "continuation"] {
        let probe = Probe::default();
        let seen = probe.clone();
        let refusal = Reply::decide(move |_| {
            let session = seen.session();
            match mutation {
                "session" => session.set("untouched", json!({"marker": [false, 0, "changed"]})),
                "continuation" => session.set_service_id(Some("changed-parent".into())),
                _ => {}
            }
            refuse(FIRST)
        });
        let client = storing(FakeClient::new([
            refusal,
            kept(r#"{"answer": 42}"#, "S1").into(),
        ]));
        let mut host = host(durable(builder(&client).provider(probe.clone())));
        let mut request = request("first", &["B"]);
        request["response_format"] = is_schema();
        request["options"] = json!({"metadata": {"nested": "original"}});
        let answer = host.call("run", Some(request)).await.unwrap().unwrap();
        if mutation == "unchanged" {
            assert_eq!(answer["value"], json!({"answer": 42}));
            let calls = client.requests();
            assert_eq!(calls.len(), 2);
            assert_eq!(probe.inputs(), [["B"], ["B"]]);
            assert_eq!(calls[0].options.metadata, calls[1].options.metadata);
            assert_eq!(taken(&host), ["occ-B"]);
        } else {
            let answer = serde_json::from_value(answer).unwrap();
            check_failed(&host, "first", &answer, "ChatClient", FIRST);
            assert_eq!(client.calls(), 1, "{mutation}");
            assert_eq!(taken(&host).len(), 0);
        }
    }
}

/// Lets the first run pass and refuses each later one.
struct FailLater(AtomicUsize);

impl Middleware<AgentContext> for FailLater {
    fn handle<'a>(
        &'a self,
        run: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            return Box::pin(async move { next.run(run).await });
        }
        let error = missing_parent("outer middleware refused before dispatch");
        Box::pin(std::future::ready(Err(error.into())))
    }
}

#[tokio::test(start_paused = true)]
async fn test_previous_attempt_observation_cannot_authorize_retry_before_client_dispatch() {
    let client = storing(FakeClient::new([refuse(FIRST)]));
    let middleware = MiddlewareSet::new().with_agent(FailLater(AtomicUsize::new(0)));
    let mut host = host(durable(builder(&client).middleware(middleware)));
    let answer = host.run(request("first", &["B"])).await;
    let text = "outer middleware refused before dispatch";
    check_failed(&host, "first", &answer, "ChatClient", text);
    assert_eq!(client.calls(), 1);
    assert_eq!(taken(&host).len(), 0);
}

#[tokio::test(start_paused = true)]
async fn test_backoff_rechecks_state_before_dispatch() {
    for is_changed in [false, true] {
        let probe = Probe::default();
        let client = storing(FakeClient::new([refuse(FIRST), kept("ok", "S1").into()]));
        let mut host = host(durable(builder(&client).provider(probe.clone())));
        let change = async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            if is_changed {
                probe.session().set("untouched", json!("during backoff"));
            }
        };
        let (answer, ()) = tokio::join!(host.run(request("first", &["B"])), change);
        if is_changed {
            assert_eq!(client.calls(), 1);
            check_failed(&host, "first", &answer, "ChatClient", FIRST);
        } else {
            assert_eq!(client.calls(), 2);
            assert_eq!(answer.text(), "ok");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_backoff_abort_reports_most_recent_refusal() {
    let probe = Probe::default();
    let client = storing(FakeClient::new([
        refuse("first refusal"),
        refuse("latest refusal"),
    ]));
    let mut host = host(durable(builder(&client).provider(probe.clone())));
    let change = async {
        // The first pause is 500 ms, and the second one is a second.
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        probe.session().set("untouched", json!("changed"));
    };
    let (answer, ()) = tokio::join!(host.run(request("first", &["B"])), change);
    check_failed(&host, "first", &answer, "ChatClient", "latest refusal");
    assert_eq!(client.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn test_opaque_non_agent_refusal_never_retries_unchanged_state() {
    // Nobody knows what an agent of the program did before it failed.
    let agent = Plain::new([Err(missing_parent("opaque refusal with unchanged session"))]);
    let durable = agent
        .durable()
        .with_history(agent_framework_durable::HistoryMode::default());
    let mut host = host(durable);
    let answer = host.run(request("first", &["B"])).await;
    let text = "opaque refusal with unchanged session";
    check_failed(&host, "first", &answer, "ChatClient", text);
    assert_eq!(agent.requests.lock().unwrap().len(), 1);
    assert_eq!(taken(&host).len(), 0);
}

#[tokio::test]
async fn test_success_receipts_follow_actual_client_owned_inputs() {
    for (is_per_call, saves_input, is_filtered) in (0..8).map(|n| (n & 1 > 0, n & 2 > 0, n & 4 > 0))
    {
        let probe = Probe::default();
        let client = FakeClient::new([say("reply-1"), say("reply-2")]);
        let agent = |is_filtered: bool| {
            let mut history = History::new(SessionHistory::new());
            history.save_input = saves_input;
            let agent = builder(&client)
                .provider(probe.clone())
                .provider(history)
                .save_each_call(is_per_call);
            durable(if is_filtered {
                agent.middleware(MiddlewareSet::new().with_agent(OnlyB))
            } else {
                agent
            })
        };
        let mut host = Host::of(agent(is_filtered), "thread");
        assert_eq!(
            host.run(request("first", &["A", "B"])).await.text(),
            "reply-1"
        );
        let (expected, names, second): (&[_], &[_], &[_]) = if is_filtered {
            (&["B"], &["occ-B"], &["A", "C"])
        } else {
            (&["A", "B"], &["occ-A", "occ-B"], &["C"])
        };
        assert_eq!(probe.inputs()[0], expected);
        assert_eq!(taken(&host), names, "{is_per_call} {saves_input}");
        assert_eq!(host.writes, 1);

        host.agent = agent(false);
        assert_eq!(
            host.run(request("second", &["A", "B", "C"])).await.text(),
            "reply-2"
        );
        assert_eq!(probe.inputs()[1], second);
        assert_eq!(taken(&host), ["occ-A", "occ-B", "occ-C"]);
    }
}

#[tokio::test]
async fn test_validation_failure_has_safe_diagnostics_and_cold_typed_delivery() {
    let logs = Logs::start();
    let client = storing(FakeClient::new([kept(
        &format!("no JSON: {PRIVATE}"),
        "S1",
    )]));
    let mut host = host(durable(builder(&client)));
    let mut request = request("first", &["B"]);
    request["response_format"] = is_schema();
    let answer = host.run(request.clone()).await;

    let safe = "Validation failed with 1 error(s). Input details omitted.";
    check_failed(&host, "first", &answer, "InvalidValue", safe);
    let result = host.raw()["data"]["terminalResults"]["first"].clone();
    assert_eq!(
        result["error"],
        json!({"code": "InvalidValue", "message": safe})
    );
    assert!(!result.to_string().contains(PRIVATE));
    assert!(!json!(answer).to_string().contains(PRIVATE));
    assert!(logs.texts().iter().all(|line| !line.contains(PRIVATE)));

    let again = host.run(request).await;
    assert_eq!(json!(again), json!(answer));
    assert_eq!((host.writes, client.calls()), (1, 1));
}

#[tokio::test]
async fn test_ordinary_errors_keep_details_and_traceback() {
    for kind in [ErrorKind::InvalidValue, ErrorKind::ChatClient] {
        let logs = Logs::start();
        let error = Error::new(kind, "ordinary error detail");
        let client = storing(FakeClient::new([Reply::Broken(Vec::new(), error)]));
        let mut host = host(durable(builder(&client)));
        let answer = host.run(request("first", &["B"])).await;
        check_failed(
            &host,
            "first",
            &answer,
            &format!("{kind:?}"),
            "ordinary error detail",
        );
        // The log names the kind and the turn. The text goes only to the caller, because a service can repeat the request in it.
        let lines = logs.texts();
        let line = lines
            .iter()
            .find(|line| line.contains("a durable agent failed"));
        let line = line.unwrap();
        assert!(
            line.contains(&format!("{kind:?}")) && line.contains("first"),
            "{line}"
        );
        assert!(!line.contains("ordinary error detail"));
    }
}

/// Fails at each call with this text.
struct FailingListener {
    text: &'static str,
    calls: Arc<Mutex<Vec<&'static str>>>,
}

impl FailingListener {
    fn fail(&self, name: &'static str) -> BoxFuture<'_, Result<()>> {
        self.calls.lock().unwrap().push(name);
        let error = Error::new(ErrorKind::InvalidValue, self.text);
        Box::pin(std::future::ready(Err(error)))
    }
}

impl TurnListener for FailingListener {
    fn update<'a>(
        &'a self,
        _: &'a AgentResponseUpdate,
        _: &'a TurnInfo,
    ) -> BoxFuture<'a, Result<()>> {
        self.fail("stream")
    }

    fn answer<'a>(&'a self, _: &'a AgentResponse, _: &'a TurnInfo) -> BoxFuture<'a, Result<()>> {
        self.fail("final")
    }
}

#[tokio::test]
async fn test_callback_warnings_sanitize_only_pydantic_failures() {
    for text in ["ordinary callback detail", PRIVATE] {
        let logs = Logs::start();
        let client = FakeClient::new([say("reply-1")]);
        let calls = Arc::default();
        let listener = FailingListener {
            text,
            calls: Arc::clone(&calls),
        };
        let mut host = Host::new(chat(&client).with_listener(Arc::new(listener)));
        assert_eq!(host.say("public question", "first").await.text(), "reply-1");
        assert_eq!(*calls.lock().unwrap(), ["stream", "final"]);
        assert_eq!(host.writes, 1);
        let warnings = logs.warnings();
        let warnings = warnings
            .iter()
            .filter(|line| line.contains("a listener of a durable turn"));
        assert_eq!(warnings.count(), 2);
        assert!(logs.texts().iter().all(|line| !line.contains(text)));
    }
}
