//! The notebook of a run.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{
    ChatContext, ChatRequest, Endpoint, Instructions, Middleware, MiddlewareFuture, Next, Session,
    Turn, from_fn,
};
use serde_json::{Value, json};

use crate::support::{assistant, texts, turn};

/// The ids of the providers, in order.
fn ids(turn: &Turn) -> Vec<&str> {
    turn.context().iter().map(|(id, _)| &**id).collect()
}

fn mark(message: &Message) -> &Value {
    &message.additional_properties["_attribution"]
}

fn new_turn() -> Turn {
    turn(&Session::new(), &[])
}

fn with_a_and_b() -> Turn {
    let mut turn = new_turn();
    turn.add_messages("a", [Message::user("a")]);
    turn.add_messages("b", [Message::user("b")]);
    turn
}

/// The texts of the providers for which `is_wanted` is true.
fn context_of(turn: &Turn, is_wanted: impl Fn(&str) -> bool) -> Vec<String> {
    let lists = turn.context().iter().filter(|(id, _)| is_wanted(id));
    lists.flat_map(|(_, list)| texts(list)).collect()
}

/// Writes its name into a list when it runs.
fn named(
    name: &'static str,
    seen: &Arc<Mutex<Vec<&'static str>>>,
) -> impl Middleware<ChatContext> + use<> {
    let seen = Arc::clone(seen);
    from_fn(move |context: &mut ChatContext, next: Next<'_, _>| {
        seen.lock().unwrap().push(name);
        Box::pin(async move { next.run(context).await })
    })
}

struct End;

impl Endpoint<ChatContext> for End {
    fn call<'a>(&'a self, _: &'a mut ChatContext) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(std::future::ready(Ok(())))
    }
}

async fn run_middleware(turn: &mut Turn) {
    let chat = turn.take_middleware().chat;
    let mut context = ChatContext::new(ChatRequest::default());
    Next::new(&chat, &End).run(&mut context).await.unwrap();
}

mod test_session_context {
    use super::*;

    #[test]
    fn test_init_defaults() {
        let mut turn = Turn::default();
        assert!(turn.session.service_id().is_none());
        assert_eq!(turn.input.len(), 0);
        assert_eq!(turn.context(), []);
        assert_eq!(turn.instructions.len(), 0);
        assert!(turn.tools.is_empty());
        assert!(turn.options.tools.is_empty() && turn.options.instructions.is_none());
        assert!(turn.values.all_json().is_empty());
        assert!(turn.take_middleware().is_empty());
    }

    #[test]
    fn test_extend_messages_creates_key() {
        let mut turn = new_turn();
        turn.add_messages("rag", [Message::user("hello")]);
        assert_eq!(ids(&turn), ["rag"]);
        assert_eq!(texts(&turn.context()[0].1), ["hello"]);
    }

    #[test]
    fn test_extend_messages_appends_to_existing() {
        let mut turn = new_turn();
        turn.add_messages("src", [Message::user("first")]);
        turn.add_messages("src", [Message::user("second")]);
        assert_eq!(ids(&turn), ["src"]);
        assert_eq!(texts(&turn.context()[0].1), ["first", "second"]);
    }

    #[test]
    fn test_extend_messages_preserves_source_order() {
        let mut turn = new_turn();
        for id in ["c", "a", "b"] {
            turn.add_messages(id, [Message::user(id)]);
        }
        turn.add_messages("c", [Message::user("more")]);
        assert_eq!(ids(&turn), ["c", "a", "b"]);
    }

    #[test]
    fn test_extend_messages_sets_attribution() {
        let mut turn = new_turn();
        let message = Message::system("context");
        turn.add_messages("rag", [message.clone()]);
        assert_eq!(mark(&turn.context()[0].1[0]), &json!({"source_id": "rag"}));
        assert!(message.additional_properties.is_empty());
    }

    #[test]
    fn test_extend_messages_does_not_overwrite_existing_attribution() {
        let mut turn = new_turn();
        let known = json!({"source_id": "custom"});
        turn.add_messages(
            "rag",
            [Message::system("context").with_property("_attribution", known.clone())],
        );
        assert_eq!(ids(&turn), ["rag"]);
        assert_eq!(mark(&turn.context()[0].1[0]), &known);
    }

    #[test]
    fn test_extend_messages_copies_messages() {
        let mut turn = new_turn();
        let message = Message::user("hello").with_property("tag", "original");
        turn.add_messages("src", [message.clone(), message.clone()]);
        let mut changed = turn.context()[0].1[0].clone();
        changed
            .additional_properties
            .insert("tag".to_owned(), json!("changed"));
        assert_eq!(message.additional_properties.len(), 1);
        for stored in &turn.context()[0].1 {
            let expected = json!({"tag": "original", "_attribution": {"source_id": "src"}});
            assert_eq!(json!(stored.additional_properties), expected);
        }
    }

    #[test]
    fn test_extend_messages_origin_session_ids_default_omits_field() {
        let mut turn = new_turn();
        turn.add_messages("rag", [Message::system("ctx")]);
        let mark = mark(&turn.context()[0].1[0]);
        assert!(mark.get("origin_session_ids").is_none());
    }

    #[test]
    fn test_extend_messages_origin_session_ids_recorded_on_attribution() {
        let mut turn = new_turn();
        let sessions = ["prior-session-id", "another-session", "prior-session-id"];
        turn.add_messages_of(
            "memory_provider",
            &sessions.map(str::to_owned),
            [Message::system("loaded from a prior session")],
        );
        let expected = json!({
            "source_id": "memory_provider",
            "origin_session_ids": ["prior-session-id", "another-session"],
        });
        assert_eq!(mark(&turn.context()[0].1[0]), &expected);
    }

    #[test]
    fn test_extend_messages_applies_all_origins_to_each_message() {
        let mut turn = new_turn();
        turn.add_messages_of(
            "memory_provider",
            &["session-a".to_owned(), "session-b".to_owned()],
            [assistant("first"), assistant("second")],
        );
        let expected = json!({
            "source_id": "memory_provider",
            "origin_session_ids": ["session-a", "session-b"],
        });
        for message in &turn.context()[0].1 {
            assert_eq!(mark(message), &expected);
        }
    }

    #[test]
    fn test_extend_messages_adds_origin_to_existing_attribution() {
        let mut turn = new_turn();
        let known = json!({
            "source_id": "custom",
            "custom_key": "value",
            "origin_session_ids": ["existing", "prior"],
        });
        turn.add_messages_of(
            "memory_provider",
            &["prior".to_owned(), "new".to_owned()],
            [Message::system("loaded").with_property("_attribution", known)],
        );
        let expected = json!({
            "source_id": "custom",
            "custom_key": "value",
            "origin_session_ids": ["existing", "prior", "new"],
        });
        assert_eq!(mark(&turn.context()[0].1[0]), &expected);
    }

    #[test]
    fn test_extend_instructions_string() {
        let mut turn = new_turn();
        turn.add_instructions("Be helpful");
        assert_eq!(turn.instructions, [Instructions::from("Be helpful")]);
    }

    #[test]
    fn test_extend_instructions_sequence() {
        let mut turn = new_turn();
        for text in ["Be helpful", "Be concise"] {
            turn.add_instructions(text);
        }
        let expected = ["Be helpful", "Be concise"].map(Instructions::from);
        assert_eq!(turn.instructions, expected);
    }

    #[tokio::test]
    async fn test_extend_middleware_creates_key_and_appends() {
        let seen = Arc::default();
        let mut turn = new_turn();
        turn.add_chat_middleware(named("first", &seen));
        turn.add_chat_middleware(named("second", &seen));
        run_middleware(&mut turn).await;
        assert_eq!(*seen.lock().unwrap(), ["first", "second"]);
    }

    #[tokio::test]
    async fn test_extend_middleware_preserves_source_order() {
        let seen = Arc::default();
        let mut turn = new_turn();
        for name in ["provider-a", "provider-b", "provider-c"] {
            turn.add_messages(name, [Message::user(name)]);
            turn.add_chat_middleware(named(name, &seen));
        }
        run_middleware(&mut turn).await;
        assert_eq!(*seen.lock().unwrap(), ids(&turn).as_slice());
    }

    #[test]
    fn test_get_messages_all() {
        assert_eq!(context_of(&with_a_and_b(), |_| true), ["a", "b"]);
    }

    #[test]
    fn test_get_messages_filter_sources() {
        assert_eq!(context_of(&with_a_and_b(), |id| id == "a"), ["a"]);
    }

    #[test]
    fn test_get_messages_exclude_sources() {
        assert_eq!(context_of(&with_a_and_b(), |id| id != "a"), ["b"]);
    }

    #[test]
    fn test_get_messages_include_input() {
        let mut turn = turn(&Session::new(), &["input"]);
        turn.add_messages("a", [Message::user("context")]);
        let list = agent_framework_agent::Providers::default().transcript(&turn);
        let texts = list.entries().iter().map(|entry| entry.message.text());
        assert_eq!(texts.collect::<Vec<_>>(), ["context", "input"]);
    }

    #[test]
    fn test_get_messages_include_response() {
        let turn = new_turn().finish(AgentResponse::new(vec![assistant("reply")]));
        assert_eq!(texts(&turn.answer.messages), ["reply"]);
    }

    #[test]
    fn test_response_readonly() {
        // Before the answer there is a `Turn`, which has no place for it. After it there is a `FinishedTurn`.
        let answer = AgentResponse::new(vec![assistant("reply")]);
        let mut turn = turn(&Session::new(), &["input"]);
        turn.add_messages("a", [Message::user("context")]);
        let finished = turn.finish(answer.clone());
        assert_eq!(finished.answer, answer);
        assert_eq!(texts(&finished.input), ["input"]);
        assert_eq!(finished.context.len(), 1);
    }
}
