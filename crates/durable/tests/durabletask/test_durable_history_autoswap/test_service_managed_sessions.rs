//! The service keeps the conversation.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, ChatOptions, ClientInfo, History, RunRequest,
};
use agent_framework_durable::DurableAgent;
use agent_framework_testkit::{FakeClient, Reply, say};
use serde_json::{Value, json};

use crate::history::texts;
use crate::host::{Host, chat};
use crate::service::{Probe, Store, builder, codes, durable, kept, saved_session, storing};

fn sent(client: &FakeClient) -> Vec<Vec<String>> {
    let requests = client.requests();
    let sent = requests.iter().map(|request| {
        let messages: Vec<_> = request.messages.visible().cloned().collect();
        texts(&messages)
    });
    sent.collect()
}

#[tokio::test]
async fn test_core_pipeline_isolates_service_and_local_branches_after_json_reload() {
    // The service of the model keeps the first and the last turn. The state keeps the two turns between.
    for is_external in [false, true] {
        for (stores_by_default, of_agent, for_service, for_us) in [
            (true, None, None, Some(false)),
            (false, Some(true), None, Some(false)),
            (false, None, Some(true), None),
            (true, Some(false), Some(true), None),
        ] {
            let client = FakeClient::new([
                kept("reply-1", "service-branch-1"),
                say("reply-2"),
                say("reply-3"),
                kept("reply-4", "service-branch-4"),
            ]);
            let client = client.with_info(ClientInfo {
                stores_by_default,
                ..ClientInfo::default()
            });
            let probe = Probe::default();
            let store = Store::new("external");
            let agent = || {
                let options = ChatOptions {
                    store: of_agent,
                    ..ChatOptions::default()
                };
                let mut agent = builder(&client).options(&options);
                if is_external {
                    agent = agent.provider(History::new(store.clone()));
                }
                durable(agent.provider(probe.clone()))
            };
            let mut host = Host::new(agent());
            let prompts = [
                "service-first",
                "local-first",
                "local-second",
                "service-resumed",
            ];
            let mut answers = Vec::new();
            for (number, prompt) in prompts.into_iter().enumerate() {
                host.agent = agent();
                let is_service = number == 0 || number == 3;
                let store = if is_service { for_service } else { for_us };
                let mut request = json!({"message": prompt, "correlationId": format!("c{number}")});
                if let Some(store) = store {
                    request["options"] = json!({"store": store});
                }
                let answer = host.run(request).await;
                assert_eq!(answer.text(), format!("reply-{}", number + 1));
                answers.push(json!(answer));
                assert_eq!(host.writes, number + 1);
                let id = if number == 3 {
                    "service-branch-4"
                } else {
                    "service-branch-1"
                };
                let session = saved_session(&host);
                assert_eq!(session["service_session_id"], id);
                assert_eq!(session["state"].get("in_memory"), None);
                let ours = if is_external { 0 } else { [0, 2, 4, 4][number] };
                assert_eq!(host.talk().len(), ours);
            }
            let local = ["local-first", "reply-2", "local-second"];
            let expected = [
                &["service-first"][..],
                &local[..1],
                &local,
                &["service-resumed"],
            ];
            assert_eq!(sent(&client), expected);
            let requests = client.requests();
            let ids: Vec<_> = requests
                .iter()
                .map(|request| request.options.conversation_id.as_deref())
                .collect();
            assert_eq!(ids, [None, None, None, Some("service-branch-1")]);
            assert_eq!(probe.inputs(), prompts.map(|prompt| [prompt]));
            if is_external {
                assert_eq!(store.texts(), [&local[..], &["reply-3"]].concat());
            }
            for (number, answer) in answers.iter().enumerate() {
                assert_eq!(
                    json!(host.say("again", &format!("c{number}")).await),
                    *answer
                );
            }
        }
    }
}

#[tokio::test]
async fn test_core_client_stream_refusal_after_before_hook_is_terminal() {
    let error =
        agent_framework_core::types::Error::new(ErrorKind::Unsupported, "stream is not supported");
    let client = storing(FakeClient::new([Reply::Broken(Vec::new(), error)]));
    let probe = Probe::default();
    let mut host = Host::new(durable(builder(&client).provider(probe.clone())));
    let answer = host.say("service-first", "refused").await;
    assert_eq!(sent(&client), [["service-first"]]);
    assert_eq!(probe.inputs(), [["service-first"]]);
    assert_eq!(answer.text(), "Unsupported: stream is not supported");
    assert_eq!(codes(&answer), ["Unsupported"]);
    assert_eq!(host.writes, 1);
    assert_eq!(host.state().message_count(), 0);
    assert_eq!(saved_session(&host)["service_session_id"], Value::Null);
    let raw = host.raw();
    assert_eq!(
        raw["data"]["completionReceipts"]["refused"]["outcome"],
        "failed"
    );
    assert_eq!(
        json!(host.say("service-first", "refused").await),
        json!(answer)
    );
}

async fn four_turns(client: &FakeClient, options: Value) -> Host {
    let mut host = Host::new(chat(client));
    for number in 0..4 {
        let turn = format!("c{number}");
        let request =
            json!({"message": format!("m{number}"), "correlationId": turn, "options": options});
        host.run(request).await;
    }
    host
}

#[tokio::test]
async fn test_a_service_owned_run_is_not_sent_its_own_history() {
    // This service gives no id for the conversation.
    let client = storing(FakeClient::default());
    four_turns(&client, json!({})).await;
    let counts: Vec<_> = sent(&client).iter().map(Vec::len).collect();
    assert_eq!(counts, [1, 1, 1, 1]);
}

#[tokio::test]
async fn test_a_client_side_run_does_get_its_history() {
    let client = storing(FakeClient::default());
    four_turns(&client, json!({"store": false})).await;
    let counts: Vec<_> = sent(&client).iter().map(Vec::len).collect();
    assert_eq!(counts, [1, 3, 5, 7]);
}

#[tokio::test]
async fn test_a_client_side_run_does_not_grow_opaque_session_state() {
    let client = storing(FakeClient::default());
    let host = four_turns(&client, json!({"store": false})).await;
    assert_eq!(saved_session(&host)["state"], json!({}));
    assert_eq!(host.state().message_count(), 8);
}

/// The id of the service and the messages of each run.
type Seen = Arc<Mutex<Vec<(Option<Value>, Vec<String>)>>>;

/// An agent on another machine: its service has the conversation, and it names it in the session.
#[derive(Default)]
struct Remote {
    info: AgentInfo,
    seen: Seen,
}

impl Agent for Remote {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let session = request.session.unwrap();
        let seen = (session.service_id(), texts(&request.input));
        self.seen.lock().unwrap().push(seen);
        session.set_service_id(Some("svc-thread-1".into()));
        AgentStream::from_response(crate::history::answer("ok"))
    }
}

async fn two_remote_turns() -> (Host, Vec<(Option<Value>, Vec<String>)>) {
    let agent = Remote::default();
    let seen = Arc::clone(&agent.seen);
    let mut host = Host::new(DurableAgent::named("svc", Arc::new(agent)).unwrap());
    host.say("first", "c0").await;
    host.say("second", "c1").await;
    let seen = seen.lock().unwrap().clone();
    (host, seen)
}

#[tokio::test]
async fn test_only_new_messages_are_sent() {
    let (_, seen) = two_remote_turns().await;
    assert_eq!(seen[1].1, ["second"]);
}

#[tokio::test]
async fn test_service_conversation_id_is_persisted_and_restored() {
    let (host, seen) = two_remote_turns().await;
    assert_eq!(seen[0].0, None);
    assert_eq!(seen[1].0, Some("svc-thread-1".into()));
    assert_eq!(saved_session(&host)["service_session_id"], "svc-thread-1");
}
