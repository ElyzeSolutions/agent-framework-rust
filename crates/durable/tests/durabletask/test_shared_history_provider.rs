//! Names and hidden messages after a restart.

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ContextProvider, History, Tool, Turn};
use agent_framework_durable::SessionState;
use agent_framework_testkit::{FakeClient, Reply, describe, results, say, tool};
use serde_json::json;

use crate::history::{loaded, loaded_texts, names, rows, work};
use crate::host::Host;
use crate::retention::{old, push, text};
use crate::service::{Store, builder, durable, kept, saved_session, storing, with_values};
use crate::test_invocation_safety::{call_lookup, failure};

/// A name goes into the state together with the next change. Until then each start gives the same one.
#[test]
fn test_generated_internal_ids_survive_json_cold_reload_without_rewriting_public_ids() {
    let mut state = SessionState::new();
    let questions = [
        text("shared", "user", "question"),
        text("shared", "user", "follow-up"),
    ];
    push(&mut state, "request", Some("seed"), old(), &questions);
    let mut answer = text("", "assistant", "answer");
    answer.as_object_mut().unwrap().remove("messageId");
    push(&mut state, "response", Some("seed"), old(), &[answer]);
    let ids = |state: &SessionState| -> Vec<_> {
        loaded(state)
            .into_iter()
            .map(|one| one.message_id)
            .collect()
    };
    let first = ids(&state);
    let mut cold: SessionState = SessionState::from_json(state.json().clone()).unwrap();
    assert_eq!(ids(&cold), first);
    work(&mut cold, |messages| {
        for message in messages {
            let marks = &mut message.additional_properties;
            marks.insert("mark".to_owned(), true.into());
        }
    });
    let own: Vec<_> = names(&cold).into_iter().map(Some).collect();
    assert_eq!(own, first);
    let public: Vec<_> = rows(&cold)
        .iter()
        .map(|row| row["messageId"].clone())
        .collect();
    assert_eq!(public, [json!("shared"), json!("shared"), json!(null)]);
}

/// The hidden message stays in the session, so compaction can look at it. The framework leaves it out of the request.
#[test]
fn test_skip_excluded_hides_context_but_never_physically_deletes_history() {
    let mut state = SessionState::new();
    let mut hidden = text("hidden-id", "user", "hidden");
    hidden["extensionData"] = json!({"_excluded": true});
    let questions = [text("visible-id", "user", "visible"), hidden];
    push(&mut state, "request", Some("seed"), old(), &questions);
    let answer = text("answer-id", "assistant", "answer");
    push(&mut state, "response", Some("seed"), old(), &[answer]);
    assert_eq!(loaded_texts(&state), ["visible", "hidden", "answer"]);
    let messages = loaded(&state);
    let hidden: Vec<_> = messages
        .iter()
        .map(|message| message.additional_properties.get("_excluded") == Some(&true.into()))
        .collect();
    assert_eq!(hidden, [false, true, false]);
}

/// The service keeps the first and the third turn. The history of the program has only the second one, and the copy has all.
#[tokio::test]
async fn test_service_owner_true_false_true_preserves_external_primary_and_store_only_sink() {
    let (primary, sink) = (Store::new("external"), Store::new("audit"));
    let answers = [
        kept("answer-1", "service-thread"),
        say("answer-2"),
        kept("answer-3", "service-thread"),
    ];
    let client = storing(FakeClient::new(answers));
    let agent = builder(&client)
        .provider(History::new(primary.clone()))
        .provider(History::new(sink.clone()).write_only());
    let mut host = Host::new(durable(agent));
    for (turn, stores) in [(1, true), (2, false), (3, true)] {
        let request = json!({
            "message": format!("turn-{turn}"), "correlationId": format!("c{turn}"),
            "options": {"store": stores},
        });
        let answer = host.run(request).await;
        assert_eq!(answer.text(), format!("answer-{turn}"));
    }
    assert_eq!(primary.texts(), ["turn-2", "answer-2"]);
    let all = [
        "turn-1", "answer-1", "turn-2", "answer-2", "turn-3", "answer-3",
    ];
    assert_eq!(sink.texts(), all);
    assert_eq!(host.talk().len(), 0);
}

/// Gives a tool to each run.
struct ToolSource(Tool);

impl ContextProvider for ToolSource {
    fn id(&self) -> &'static str {
        "provider-tools"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_tool(self.0.clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

/// Python writes the result into the history when the turn ends. Here the session keeps it, and the next turn sends and saves it.
#[tokio::test]
async fn test_tool_loop_failure_finalizes_the_pending_tool_result_once_before_manual_persist() {
    for is_per_call in [false, true] {
        let lookup = tool("lookup", &["key"], |_| "found".to_owned());
        let client = FakeClient::new([Reply::from(call_lookup(None)), failure("model failed")]);
        let agent = builder(&client)
            .provider(History::new(SessionHistory::new()))
            .provider(ToolSource(lookup.clone()))
            .save_each_call(is_per_call);
        let mut host = with_values(durable(agent), json!({"foreign": {"pending": [false, 0]}}));
        host.say("question", "c0").await;
        assert_eq!((lookup.call_count(), host.writes), (1, 1));
        assert_eq!(
            saved_session(&host)["state"]["foreign"],
            json!({"pending": [false, 0]})
        );
        let state = host.state();
        let mut messages = loaded(&state);

        messages.retain(|message| message.text() == "question");
        assert_eq!(messages.len(), usize::from(is_per_call));
        host.say("next", "c1").await;
        let sent = client.requests().pop().unwrap();
        let next = [
            "user:text:question",
            "assistant:function_call:call-1",
            "tool:function_result:call-1",
            "user:text:next",
        ];
        assert_eq!(describe(sent.messages.visible()), next, "{is_per_call}");
        assert_eq!(results(&loaded(&host.state())).len(), 1);
    }
}
