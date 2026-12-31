//! A caller can send a message again until the conversation has it. Here middleware takes "A" away, so only "B" can count.

use agent_framework_agent::SessionHistory;
use agent_framework_core::{History, MiddlewareSet, Tool};
use agent_framework_testkit::{FakeClient, Reply, say, tool};
use serde_json::json;

use crate::history::texts;
use crate::host::Host;
use crate::service::{OnlyB, Store, builder, codes, durable, kept, request, storing, taken};
use crate::test_invocation_safety::{call_lookup, failure};

/// All ways to keep the messages: in a store of the program, after each call, and with the input.
fn ways() -> impl Iterator<Item = (bool, bool, bool)> {
    (0..8).map(|n| (n & 1 > 0, n & 2 > 0, n & 4 > 0))
}

struct Setup {
    host: Host,
    store: Store,
    is_external: bool,
}

impl Setup {
    fn new(
        client: &FakeClient,
        (is_external, is_per_call, saves_input): (bool, bool, bool),
        saves_answers: bool,
        tools: Vec<Tool>,
    ) -> Self {
        let store = Store::new("external");
        let mut history = if is_external {
            History::new(store.clone())
        } else {
            History::new(SessionHistory::new())
        };
        history.save_input = saves_input;
        history.save_answers = saves_answers;
        let agent = builder(client)
            .tools(tools)
            .provider(history)
            .middleware(MiddlewareSet::new().with_agent(OnlyB))
            .save_each_call(is_per_call);
        Self {
            host: Host::of(durable(agent), "thread"),
            store,
            is_external,
        }
    }

    /// The conversation, wherever it is.
    fn texts(&self) -> Vec<String> {
        if self.is_external {
            assert_eq!(self.host.talk().len(), 0);
            return self.store.texts();
        }
        self.host.talk().into_iter().map(|(_, text)| text).collect()
    }
}

fn sent(client: &FakeClient) -> Vec<Vec<String>> {
    let requests = client.requests();
    let sent = requests.iter().map(|request| {
        let messages: Vec<_> = request.messages.visible().cloned().collect();
        texts(&messages)
    });
    sent.collect()
}

#[tokio::test]
async fn test_success_accepts_only_post_middleware_inputs_without_extra_writes() {
    for way in ways() {
        for saves_answers in [false, true] {
            let client = FakeClient::new([say("answer-1")]);
            let mut setup = Setup::new(&client, way, saves_answers, Vec::new());
            let answer = setup.host.run(request("first", &["A", "B"])).await;
            assert_eq!(answer.text(), "answer-1");
            assert_eq!(sent(&client), [["B"]]);
            assert_eq!(taken(&setup.host), ["occ-B"], "{way:?}");
            let expected = [(way.2, "B"), (saves_answers, "answer-1")];
            let expected = expected.iter().filter(|(is_saved, _)| *is_saved);
            let expected: Vec<_> = expected.map(|(_, text)| *text).collect();
            assert_eq!(setup.texts(), expected, "{way:?}");
            assert_eq!(setup.host.writes, 1);
        }
    }
}

#[tokio::test]
async fn test_failed_model_or_save_does_not_accept_inputs() {
    for way in ways() {
        for is_model in [true, false] {
            // The state is saved with the turn, so only a store of the program can fail alone.
            if !is_model && !way.0 {
                continue;
            }
            let reply = if is_model {
                failure("model failed")
            } else {
                say("answer-1").into()
            };
            let client = FakeClient::new([reply]);
            let mut setup = Setup::new(&client, way, true, Vec::new());
            *setup.store.is_broken.lock().unwrap() = !is_model;
            let answer = setup.host.run(request("first", &["A", "B"])).await;
            assert_eq!(
                codes(&answer),
                [if is_model { "ChatClient" } else { "Storage" }]
            );
            assert_eq!(sent(&client), [["B"]]);
            assert_eq!(taken(&setup.host).len(), 0, "{way:?}");
        }
    }
}

#[tokio::test]
async fn test_service_owned_history_hooks_do_not_accept_or_store_inputs() {
    for way in ways() {
        let client = storing(FakeClient::new([kept("answer-1", "S1")]));
        let mut setup = Setup::new(&client, way, true, Vec::new());
        setup.host.run(request("first", &["A", "B"])).await;
        assert_eq!(sent(&client), [["B"]]);
        assert_eq!(setup.texts().len(), 0);
        assert_eq!(setup.store.calls.lock().unwrap().len(), 0);
        // The service has it now.
        assert_eq!(taken(&setup.host), ["occ-B"]);
    }
}

#[tokio::test]
async fn test_successful_per_call_receipts_survive_a_later_model_failure() {
    for way in ways() {
        let lookup = tool("lookup", &["key"], |_| "found".to_owned());
        let client = FakeClient::new([Reply::from(call_lookup(None)), failure("model failed")]);
        let mut setup = Setup::new(&client, way, true, vec![lookup]);
        let mut request = request("first", &["A", "B"]);
        request["enable_tool_calls"] = json!(true);
        let answer = setup.host.run(request).await;
        assert_eq!(codes(&answer), ["ChatClient"]);
        let (is_external, is_per_call, saves_input) = way;
        // Only the state says what it has. A store of the program does not, so there the caller can send the message again.
        let is_taken = is_per_call && saves_input && !is_external;
        let expected: &[&str] = if is_taken { &["occ-B"] } else { &[] };
        assert_eq!(taken(&setup.host), expected, "{way:?}");
        let texts = setup.texts();
        assert_eq!(texts.contains(&"B".to_owned()), is_per_call && saves_input);
        assert!(!texts.contains(&"A".to_owned()));
    }
}
