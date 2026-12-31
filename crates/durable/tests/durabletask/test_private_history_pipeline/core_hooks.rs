//! The hooks of the engine with a durable history.

use super::*;

/// Gives one message for each run.
struct AddContext(&'static str);

impl ContextProvider for AddContext {
    fn id(&self) -> &str {
        self.0
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_messages(self.0, [Message::user(format!("context-{}", self.0))]);
        Box::pin(std::future::ready(Ok(())))
    }
}

fn talk(host: &Host) -> Vec<String> {
    host.talk().into_iter().map(|(_, text)| text).collect()
}

fn sent(client: &FakeClient, call: usize) -> Vec<String> {
    let requests = client.requests();
    let messages = requests[call].messages.visible();
    messages.map(Message::text).collect()
}

#[tokio::test]
async fn test_all_store_flags_survive_substitution_and_control_real_core_hooks() {
    let contexts = [
        (SaveContext::No, &[][..]),
        (SaveContext::All, &["context-selected", "context-other"]),
        (SaveContext::Of(Vec::new()), &[]),
        (
            SaveContext::Of(vec!["selected".to_owned()]),
            &["context-selected"],
        ),
    ];
    for (save_context, context) in contexts {
        for flags in 0..8 {
            let (is_per_call, input, answers) = (flags & 1 > 0, flags & 2 > 0, flags & 4 > 0);
            let client = FakeClient::new([say("answer-1")]);
            let mut history = History::new(SessionHistory::with_id("custom-history"));
            history.save_input = input;
            history.save_answers = answers;
            history.save_context = save_context.clone();
            let agent = builder(&client)
                .provider(history)
                .provider(AddContext("selected"))
                .provider(AddContext("other"))
                .save_each_call(is_per_call);
            let mode = HistoryMode::Session("custom-history".to_owned());
            let mut host = Host::new(durable(agent).with_history(mode));
            host.say("input", "c0").await;
            let mut expected = context.to_vec();
            expected.extend(input.then_some("input"));
            let has_request = !expected.is_empty();
            expected.extend(answers.then_some("answer-1"));
            assert_eq!(talk(&host), expected, "{save_context:?} {flags}");
            let mut kinds = kinds(&host.state());
            kinds.dedup();
            let request = has_request.then_some("request");
            let expected: Vec<_> = request
                .into_iter()
                .chain(answers.then_some("response"))
                .collect();
            assert_eq!(kinds, expected);
            assert_eq!(
                sent(&client, 0),
                ["context-selected", "context-other", "input"]
            );
        }
    }
}

#[tokio::test]
async fn test_service_ownership_suppresses_only_durable_history() {
    for is_per_call in [false, true] {
        let mut seed = SessionState::new();
        let messages = [text("seed", "user", "seed question")];
        push(&mut seed, "request", Some("seed"), old(), &messages);
        let sink = Store::new("audit");
        let client = storing(FakeClient::new([kept("answer-1", "S1")]));
        let agent = builder(&client)
            .provider(History::new(SessionHistory::new()))
            .provider(History::new(sink.clone()).write_only())
            .save_each_call(is_per_call);
        let mut host = Host::new(durable(agent)).with_state(&Value::Object(seed.json().clone()));
        host.say("service input", "c0").await;
        assert_eq!(talk(&host), ["seed question"]);
        assert_eq!(sent(&client, 0), ["service input"]);
        assert_eq!(sink.texts(), ["service input", "answer-1"]);
    }
}

#[tokio::test]
async fn test_failure_finalization_respects_real_core_cadence_and_store_flags() {
    for flags in 0..8 {
        let (is_per_call, input, answers) = (flags & 1 > 0, flags & 2 > 0, flags & 4 > 0);
        let lookup = tool("lookup", &["key"], |_| "found".to_owned());
        let client = FakeClient::new([Reply::from(call_lookup(None)), failure("model failed")]);
        let mut history = History::new(SessionHistory::new());
        history.save_input = input;
        history.save_answers = answers;
        let agent = builder(&client)
            .tools(vec![lookup.clone()])
            .provider(history)
            .save_each_call(is_per_call);
        let mut host = Host::new(durable(agent));
        host.say("question", "c0").await;
        assert_eq!((client.calls(), lookup.call_count()), (2, 1));
        let state = host.state();
        let mut messages = Vec::new();
        for entry in state.entries() {
            messages.extend(entry.messages().unwrap());
        }
        // The question and the call are saved after the first call of the model.
        let saved = |text: &str| messages.iter().filter(|one| one.text() == text).count();
        assert_eq!(saved("question"), usize::from(is_per_call && input));
        // The session keeps the result, and the next turn sends it with everything that no history has.
        assert_eq!(results(&messages).len(), 0, "{flags}");
        check_quiet(&state);
        host.say("next", "c1").await;
        let sent = client.requests().pop().unwrap();
        let mut next = vec![
            "user:text:question",
            "assistant:function_call:call-1",
            "tool:function_result:call-1",
            "user:text:next",
        ];
        match (is_per_call, input, answers) {
            // One saved text alone is no proof that it is the same one: a person can say it two times.
            (true, true, false) => next.insert(0, "user:text:question"),
            // The history has the call, and its result stays directly behind it. The question is in no history, so the session sends it.
            (true, false, true) => next[..3].rotate_left(1),
            _ => {}
        }
        assert_eq!(describe(sent.messages.visible()), next, "{flags}");
    }
}

/// Each turn makes one more summary. What it covers stays in the state, and the model gets only the rest.
#[tokio::test]
async fn test_repeated_core_summaries_preserve_excluded_storage_and_cold_reload() {
    let writer = FakeClient::new((0..3).map(|turn| say(format!("summary-{turn}"))));
    let client = FakeClient::new((0..3).map(|turn| say(format!("response-{turn}"))));
    let mut seed = SessionState::new();
    let question = text("q", "user", "seed question");
    push(&mut seed, "request", Some("seed"), old(), &[question]);
    let reply = text("a", "assistant", "seed answer");
    push(&mut seed, "response", Some("seed"), old(), &[reply]);
    let mut host = Host::new(chat(&client)).with_state(&Value::Object(seed.into_json()));
    for turn in 0..3 {
        // After a restart there is a new strategy.
        let strategy = SummarizationStrategy::new(Arc::new(writer.clone()))
            .with_target_count(2)
            .unwrap()
            .with_threshold(0);
        let agent = builder(&client)
            .provider(CompactionProvider::new().with_after(Arc::new(strategy)))
            .provider(History::new(SessionHistory::new().skip_excluded()));
        host.agent = durable(agent);
        host.say(&format!("question-{turn}"), &format!("c{turn}"))
            .await;
        let state = host.state();
        check_quiet(&state);
        let shown = loaded(&state).into_iter();
        let shown: Vec<_> = shown
            .filter(|one| one.additional_properties.get("_excluded") != Some(&true.into()))
            .map(|one| one.text())
            .collect();
        let expected = [
            format!("summary-{turn}"),
            format!("question-{turn}"),
            format!("response-{turn}"),
        ];
        assert_eq!(shown, expected);
        assert_eq!(state.message_count(), 2 + 3 * (turn + 1));
        let own = names(&state);
        let different: HashSet<_> = own.iter().collect();
        assert_eq!(different.len(), own.len());
        // The links of the newest summary and of the messages that it covers name each other.
        let marks = saved_marks(&state);
        let place = loaded_texts(&state)
            .iter()
            .position(|text| *text == expected[0]);
        let newest = &own[place.unwrap()];
        let covered = &marks[newest]["_group"]["_summary_of_message_ids"];
        for id in covered.as_array().unwrap() {
            let source = &marks[id.as_str().unwrap()];
            assert_eq!(source["_excluded"], true);
            assert_eq!(
                source["_group"]["_summarized_by_summary_id"],
                newest.as_str()
            );
        }
    }
    let texts = talk(&host);
    assert!(texts.contains(&"seed question".to_owned()));
    assert_eq!(writer.calls(), 3);
}
