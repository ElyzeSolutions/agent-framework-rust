//! Context providers, and a history as one of them.

use agent_framework_agent::HistoryMode;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, MergeMode, Message, Role,
};
use agent_framework_core::{ContextProvider, History, SaveContext, Session};

use crate::support::{Recorder, assistant, end, one, turn};

mod test_context_provider {
    use super::*;

    struct Plain;

    impl ContextProvider for Plain {
        fn id(&self) -> &'static str {
            "test"
        }
    }

    #[test]
    fn test_source_id_required() {
        assert_eq!(Plain.id(), "test");
        assert!(one(Plain).iter().all(|provider| provider.id() == "test"));
    }

    #[tokio::test]
    async fn test_before_run_is_noop() {
        let mut turn = turn(&Session::new(), &[]);
        Plain.before_run(&mut turn).await.unwrap();
        assert!(turn.context().is_empty() && turn.instructions.is_empty());
    }

    #[tokio::test]
    async fn test_after_run_is_noop() {
        let session = Session::new();
        let turn = turn(&session, &[]).finish(AgentResponse::default());
        Plain.after_run(&turn).await.unwrap();
        assert!(session.state().unwrap().is_empty());
    }
}

mod test_history_provider_base {
    use super::*;

    fn answer(text: &str) -> AgentResponse {
        AgentResponse::new(vec![assistant(text)])
    }

    #[test]
    fn test_default_flags() {
        let history = History::new(Recorder::new("mem"));
        assert!(history.load && history.save_input && history.save_answers);
        assert_eq!(history.save_context, SaveContext::No);
    }

    #[test]
    fn test_custom_flags() {
        let mut history = History::new(Recorder::new("audit"));
        history.load = false;
        history.save_input = false;
        history.save_context = SaveContext::Of(vec!["rag".to_owned()]);
        let providers = one(history);
        let history = providers.histories().next().unwrap();
        assert!(!history.load && !history.save_input);
        assert_eq!(
            history.save_context,
            SaveContext::Of(vec!["rag".to_owned()])
        );
    }

    #[tokio::test]
    async fn test_before_run_loads_messages() {
        let mut store = Recorder::new("mem");
        store.loads = vec![Message::user("history")];
        let mut turn = turn(&Session::with_id("s1"), &[]);
        let providers = one(History::new(store));
        providers
            .before_run(&mut turn, HistoryMode::AtEnd)
            .await
            .unwrap();
        let [(id, messages)] = turn.context() else {
            panic!("one list");
        };
        assert_eq!(&**id, "mem");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text(), "history");
    }

    #[tokio::test]
    async fn test_after_run_stores_inputs_and_responses() {
        let store = Recorder::new("mem");
        let turn = turn(&Session::with_id("s1"), &["hello"]);
        end(&one(History::new(store.clone())), turn, answer("hi")).await;
        assert_eq!(store.texts(), ["hello", "hi"]);
    }

    #[tokio::test]
    async fn test_after_run_stores_coalesced_code_interpreter_chunks() {
        let call = |text: &str| Content::code_interpreter_call("ci_123", vec![Content::text(text)]);
        let mut first =
            AgentResponseUpdate::new(vec![Content::code_interpreter_result("ci_123", vec![])]);
        first.role = Some(Role::ASSISTANT);
        let parts = [
            call("import").with_property("sequence_number", 1),
            call(" pandas").with_property("sequence_number", 2),
            // The last one is the whole value.
            call("import pandas as pd")
                .with_merge_mode(MergeMode::Replace)
                .with_property("sequence_number", 3),
        ];
        let parts = parts.map(|part| AgentResponseUpdate::new(vec![part]));
        let answer = AgentResponse::from_updates([first].into_iter().chain(parts)).unwrap();

        let store = Recorder::new("mem");
        let mut history = History::new(store.clone());
        history.save_input = false;
        let turn = turn(&Session::with_id("s1"), &["make a sheet"]);
        end(&one(history), turn, answer).await;

        let stored = store.stored.lock().unwrap();
        assert_eq!(stored.len(), 1);
        let contents = || stored[0].contents.iter().map(|content| &content.kind);
        let is_result = |kind: &&ContentKind| matches!(kind, ContentKind::CodeInterpreterResult(_));
        assert_eq!(contents().filter(is_result).count(), 1);
        let calls: Vec<_> = contents()
            .filter_map(|kind| match kind {
                ContentKind::CodeInterpreterCall(call) => call.inputs.as_ref(),
                _ => None,
            })
            .collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].len(), 1);
        assert_eq!(calls[0][0].as_text(), Some("import pandas as pd"));
    }

    #[tokio::test]
    async fn test_after_run_skips_inputs_when_disabled() {
        let store = Recorder::new("mem");
        let mut history = History::new(store.clone());
        history.save_input = false;
        let turn = turn(&Session::with_id("s1"), &["hello"]);
        end(&one(history), turn, answer("hi")).await;
        assert_eq!(store.texts(), ["hi"]);
    }

    #[tokio::test]
    async fn test_after_run_skips_responses_when_disabled() {
        let store = Recorder::new("mem");
        let mut history = History::new(store.clone());
        history.save_answers = false;
        let turn = turn(&Session::with_id("s1"), &["hello"]);
        end(&one(history), turn, answer("hi")).await;
        assert_eq!(store.texts(), ["hello"]);
    }

    #[tokio::test]
    async fn test_after_run_stores_context_messages() {
        let store = Recorder::new("audit");
        let mut history = History::new(store.clone()).write_only();
        history.save_context = SaveContext::All;
        let mut turn = turn(&Session::with_id("s1"), &["hello"]);
        turn.add_messages("rag", [Message::system("context")]);
        end(&one(history), turn, answer("hi")).await;
        assert_eq!(store.texts(), ["context", "hello", "hi"]);
    }

    #[tokio::test]
    async fn test_after_run_stores_context_from_specific_sources() {
        let store = Recorder::new("audit");
        let mut history = History::new(store.clone()).write_only();
        history.save_context = SaveContext::Of(vec!["rag".to_owned()]);
        let mut turn = turn(&Session::with_id("s1"), &[]);
        turn.add_messages("rag", [Message::system("rag-context")]);
        turn.add_messages("other", [Message::system("other-context")]);
        end(&one(history), turn, AgentResponse::default()).await;
        assert_eq!(store.texts(), ["rag-context"]);
    }
}
