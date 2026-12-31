//! A service that keeps the conversation: what it has after each end of a turn, and when a turn may ask again.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, BoxFuture, History, HistoryStore, MiddlewareSet, RunRequest,
    Session,
};
use agent_framework_durable::{DurableAgent, HistoryMode};
use agent_framework_testkit::{FakeClient, Reply, tool};
use serde_json::{Value, json};

use crate::history::texts;
use crate::host::Host;
use crate::service::{
    OnlyB, Probe, builder, check_failed, codes, durable, host, kept, missing_parent, refuse,
    request, saved_session, storing, taken,
};
use crate::test_invocation_safety::call_lookup;

/// A second place for all messages. It can fail.
#[derive(Clone, Default)]
struct Audit {
    error: Option<Arc<dyn Fn() -> Error + Send + Sync>>,
    /// The id at the service when the audit saves.
    seen: Arc<Mutex<Vec<Option<Value>>>>,
}

impl HistoryStore for Audit {
    fn id(&self) -> &'static str {
        "audit"
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(std::future::ready(Ok(Vec::new())))
    }

    fn save<'a>(&'a self, session: &'a Session, _: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.seen.lock().unwrap().push(session.service_id());
        let result = self.error.as_ref().map_or(Ok(()), |error| Err(error()));
        Box::pin(std::future::ready(result))
    }
}

fn agent(client: &FakeClient, audit: &Audit, is_filtered: bool) -> DurableAgent {
    let audit = History::new(audit.clone()).write_only();
    let mut agent = builder(client).provider(audit).save_each_call(true);
    if is_filtered {
        agent = agent.middleware(MiddlewareSet::new().with_agent(OnlyB));
    }
    durable(agent)
}

fn sent(client: &FakeClient) -> Vec<String> {
    let messages: Vec<_> = client.requests()[0].messages.visible().cloned().collect();
    texts(&messages)
}

#[tokio::test]
async fn test_service_receipts_and_cold_continuation_follow_completed_leaf_only() {
    for (is_filtered, fails) in [(false, false), (false, true), (true, false), (true, true)] {
        let client = storing(FakeClient::new([kept("reply-1", "S1")]));
        let mut audit = Audit::default();
        if fails {
            let error = || Error::new(ErrorKind::Storage, "audit sink unavailable");
            audit.error = Some(Arc::new(error));
        }
        let mut host = host(agent(&client, &audit, is_filtered));
        let answer = host.run(request("first", &["A", "B"])).await;

        let arrived: &[&str] = if is_filtered { &["B"] } else { &["A", "B"] };
        assert_eq!(sent(&client), arrived);
        let first = &client.requests()[0].options;
        assert_eq!(first.conversation_id.as_deref(), Some("S0"));
        assert_eq!(audit.seen.lock().unwrap().len(), 1);
        let names =
            |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| format!("occ-{id}")).collect() };
        assert_eq!(taken(&host), names(arrived));
        assert_eq!(host.talk().len(), 0);
        let session = saved_session(&host);
        assert_eq!(session["service_session_id"], "S1");
        assert_eq!(session["state"]["untouched"], json!({"marker": [false, 0]}));
        if fails {
            check_failed(&host, "first", &answer, "Storage", "audit sink unavailable");
        } else {
            assert_eq!(answer.text(), "reply-1");
        }

        let committed = host.saved.clone();
        for sends_a in [false, true] {
            let client = storing(FakeClient::new([kept("reply-2", "S2")]));
            host.agent = agent(&client, &Audit::default(), false);
            host.saved.clone_from(&committed);
            let ids: &[&str] = if sends_a {
                &["A", "B", "C"]
            } else {
                &["B", "C"]
            };
            host.run(request("next", ids)).await;
            let new: &[&str] = if is_filtered && sends_a {
                &["A", "C"]
            } else {
                &["C"]
            };
            assert_eq!(sent(&client), new);
            let next = &client.requests()[0].options;
            assert_eq!(next.conversation_id.as_deref(), Some("S1"));
            let mut all = names(&[arrived, new].concat());
            all.sort();
            assert_eq!(taken(&host), all);
            assert_eq!(saved_session(&host)["service_session_id"], "S2");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_read_only_session_control_retries_identical_parent_and_inputs_only_three_times() {
    let text = "provider refused the supplied parent";
    let refusals = (0..4).map(|_| refuse(text));
    let client = FakeClient::new(refusals.chain([Reply::from(kept("too late", "S0"))]));
    let client = storing(client);
    let (probe, audit) = (Probe::default(), Audit::default());
    let agent = builder(&client)
        .provider(probe.clone())
        .provider(History::new(audit.clone()).write_only());
    let mut host = host(durable(agent));
    let before = saved_session(&host);
    let answer = host.run(request("first", &["B"])).await;
    check_failed(&host, "first", &answer, "ChatClient", text);
    assert_eq!(client.calls(), 4);
    assert_eq!(probe.inputs(), [["B"], ["B"], ["B"], ["B"]]);
    for request in client.requests() {
        assert_eq!(request.options.conversation_id.as_deref(), Some("S0"));
        assert_eq!(request.messages.visible().count(), 1);
    }
    assert_eq!(audit.seen.lock().unwrap().len(), 0);
    assert_eq!(taken(&host).len(), 0);
    assert_eq!(saved_session(&host), before);
}

/// An agent of the program that moves its own cursor and fails then.
struct Moving {
    info: AgentInfo,
    calls: Arc<Mutex<usize>>,
}

impl Agent for Moving {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        *self.calls.lock().unwrap() += 1;
        let session = request.session.unwrap();
        session.set_service_id(Some(json!({"cursor": 1})));
        AgentStream::from_future(async { Err(missing_parent("rejected after progress")) })
    }
}

/// The input is a copy here, so only the session can change.
#[tokio::test(start_paused = true)]
async fn test_in_place_continuation_or_input_progress_blocks_retry() {
    let calls = Arc::default();
    let info = AgentInfo {
        name: Some("review".into()),
        ..AgentInfo::default()
    };
    let agent = Moving {
        info,
        calls: Arc::clone(&calls),
    };
    let agent = DurableAgent::new(Arc::new(agent)).unwrap();
    let mut state = crate::state::empty("2.0.0");
    state["data"]["session"] = crate::service::session(json!({"cursor": 0}));
    let mut host = Host::of(agent.with_history(HistoryMode::default()), "thread");
    host = host.with_state(&state);
    let answer = host.run(request("first", &["B"])).await;
    check_failed(
        &host,
        "first",
        &answer,
        "ChatClient",
        "rejected after progress",
    );
    assert_eq!(*calls.lock().unwrap(), 1);
    let session = saved_session(&host);
    assert_eq!(session["service_session_id"], json!({"cursor": 1}));
    assert_eq!(session["state"]["untouched"], json!({"marker": [false, 0]}));
    assert_eq!(taken(&host).len(), 0);
}

#[tokio::test(start_paused = true)]
async fn test_completed_leaf_with_unchanged_parent_id_blocks_later_missing_parent_retry() {
    let text = "missing parent reported after leaf completion";
    let client = storing(FakeClient::new([kept("reply-1", "S0")]));
    let audit = Audit {
        error: Some(Arc::new(move || missing_parent(text))),
        ..Audit::default()
    };
    let mut host = host(agent(&client, &audit, false));
    let answer = host.run(request("first", &["B"])).await;
    check_failed(&host, "first", &answer, "ChatClient", text);
    assert_eq!((client.calls(), audit.seen.lock().unwrap().len()), (1, 1));
    assert_eq!(taken(&host), ["occ-B"]);
    assert_eq!(saved_session(&host)["service_session_id"], "S0");
}

/// A question to a person is no answer in the wanted form, and no error.
#[tokio::test]
async fn test_first_typed_approval_from_entity_is_canonical_and_delivers_through_task_without_tool_execution()
 {
    let client = storing(FakeClient::new([call_lookup(Some("S1"))]));
    let lookup = tool("lookup", &["key"], |_| "value".to_owned());
    let agent = durable(builder(&client).tools(vec![lookup.clone().needs_approval()]));
    let mut host = Host::of(agent, "approval");
    let request = json!({
        "message": "Use lookup",
        "correlationId": "approval",
        "response_format": {
            "__response_schema_type__": "json_schema", "name": "answer", "schema": {"type": "object"},
        },
    });
    let first = host.run(request.clone()).await;
    assert_eq!(codes(&first).len(), 0);
    let asked: Vec<_> = first.user_input_requests().collect();
    assert_eq!(asked.len(), 1);
    let asked = json!(asked[0]);
    assert_eq!(asked["type"], "function_approval_request");
    assert_eq!(asked["function_call"]["call_id"], "call-1");
    assert_eq!(asked["function_call"]["name"], "lookup");
    let data = &host.raw()["data"];
    assert_eq!(
        data["completionReceipts"]["approval"]["outcome"],
        "succeeded"
    );
    assert_eq!(
        data["terminalResults"]["approval"]["response"].get("value"),
        None
    );
    let again = host.run(request).await;
    assert_eq!(json!(again), json!(first));
    assert_eq!(
        (client.calls(), lookup.call_count(), host.writes),
        (1, 0, 1)
    );
}
