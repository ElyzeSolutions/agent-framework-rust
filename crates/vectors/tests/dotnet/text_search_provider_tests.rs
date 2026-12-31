use std::sync::{Arc, Mutex};

use agent_framework_core::{ContextProvider, Session, Turn};
use agent_framework_types::{Error, ErrorKind, Message, Raw, Role};
use agent_framework_vectors::providers::{LogData, TextSearch, TextSearchResult};
use serde_json::json;
use tracing::Level;

use crate::support::logs::Logs;
use crate::support::{added, finish, turn};

const ID: &str = "TextSearchProvider";

type Questions = Arc<Mutex<Vec<String>>>;

/// A search with these results, and the questions that it gets.
fn finding(results: &[TextSearchResult]) -> (TextSearch, Questions) {
    let questions = Questions::default();
    let (kept, results) = (Arc::clone(&questions), results.to_vec());
    let search = TextSearch::new(move |question| {
        kept.lock().unwrap().push(question);
        let results = results.clone();
        async move { Ok(results) }
    });
    (search, questions)
}

fn failing(kind: ErrorKind) -> TextSearch {
    TextSearch::new(move |_| async move { Err(Error::new(kind, "Search Failed")) })
}

fn two_documents() -> [TextSearchResult; 2] {
    ["1", "2"].map(|number| {
        TextSearchResult::new(format!("Content of Doc{number}"))
            .source_name(format!("Doc{number}"))
            .source_link(format!("http://example.com/doc{number}"))
    })
}

fn asking(text: &str) -> Turn {
    turn(&Session::new(), [Message::user(text)])
}

async fn ask_in(search: &TextSearch, session: &Session, text: &str) {
    let mut turn = turn(session, [Message::user(text)]);
    search.before_run(&mut turn).await.unwrap();
}

/// A run with these messages, without an answer.
async fn run(search: &TextSearch, session: &Session, input: impl IntoIterator<Item = Message>) {
    finish(search, turn(session, input), Vec::new()).await;
}

/// Messages of the person and of the model, one after the other.
fn talk<const N: usize>(texts: [&str; N]) -> impl Iterator<Item = Message> {
    let texts = texts.into_iter().enumerate();
    texts.map(|(index, text)| {
        if index % 2 == 0 {
            Message::user(text)
        } else {
            Message::assistant(text)
        }
    })
}

fn mixed(session: &Session) -> Turn {
    let mut turn = turn(session, [Message::user("External message")]);
    let system = |text: &str| Message::system(text);
    turn.add_messages("HistorySource", [system("From history")]);
    turn.add_messages("ContextSource", [system("From context provider")]);
    turn
}

fn last(questions: &Questions) -> String {
    questions.lock().unwrap().last().unwrap().clone()
}

/// The text for the model, with the two texts around it.
fn formatted(prompt: Option<&str>, citations: Option<&str>) -> String {
    let prompt = prompt.unwrap_or("## Additional Context\nConsider the following information from source documents when responding to the user:");
    let citations = citations.unwrap_or("Include citations to the source document with document name and link if document name and link is available.");
    format!(
        "{prompt}\n\
        SourceDocName: Doc1\nSourceDocLink: http://example.com/doc1\nContents: Content of Doc1\n----\n\
        SourceDocName: Doc2\nSourceDocLink: http://example.com/doc2\nContents: Content of Doc2\n----\n\
        {citations}\n"
    )
}

fn with_prompts(search: TextSearch, prompts: Option<(&str, &str)>) -> TextSearch {
    match prompts {
        Some((prompt, citations)) => search.prompt(prompt).citations(citations),
        None => search,
    }
}

const PROMPTS: [Option<(&str, &str)>; 2] = [
    None,
    Some(("Custom context prompt", "Custom citations prompt")),
];

#[tokio::test]
async fn state_keys_returns_default_key_when_no_options_provided() {
    let search = finding(&[]).0.recent_messages(1);
    assert_eq!(search.id(), ID);
    let session = Session::new();
    run(&search, &session, talk(["text"])).await;
    assert!(session.contains(ID));
}

#[tokio::test]
async fn state_keys_returns_custom_key_when_set_via_options() {
    let search = finding(&[]).0.recent_messages(1).with_id("custom-key");
    let session = Session::new();
    run(&search, &session, talk(["text"])).await;
    assert!(session.contains("custom-key"));
    assert!(!session.contains(ID));
}

#[tokio::test]
async fn invoking_async_should_inject_formatted_results_async() {
    for prompts in PROMPTS {
        let (logs, _guard) = Logs::start(Level::TRACE);
        let (search, questions) = finding(&two_documents());
        let search = with_prompts(search, prompts).log_data(LogData::Shown);
        let input = ["Sample user question?", "Additional part"].map(Message::user);
        let mut turn = turn(&Session::new(), input.clone());
        search.before_run(&mut turn).await.unwrap();
        let question = "Sample user question?\nAdditional part";
        assert_eq!(*questions.lock().unwrap(), [question]);
        assert_eq!(turn.instructions.len(), 0);
        assert_eq!(turn.input, input);
        let [(id, messages)] = turn.context() else {
            panic!("one provider adds messages");
        };
        assert_eq!(&**id, ID);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, Role::USER);
        assert!(
            messages[0]
                .additional_properties
                .contains_key("_attribution")
        );
        let expected = formatted(prompts.map(|both| both.0), prompts.map(|both| both.1));
        assert_eq!(messages[0].text(), expected);

        let events = logs.events();
        assert_eq!(events.len(), 2);
        assert_eq!(
            (events[0].level, events[0].get("count")),
            (Level::INFO, "2")
        );
        assert_eq!(events[1].level, Level::TRACE);
        assert_eq!(events[1].get("input"), question);
        assert_eq!(events[1].get("output"), expected);
    }
}

#[tokio::test]
async fn invoking_async_redacts_log_data_based_on_options_async() {
    let cases: [(LogData, Option<&str>); 3] = [
        (LogData::Hidden, Some("<redacted>")),
        (LogData::masked(|_| "***".to_owned()), Some("***")),
        (LogData::Shown, None),
    ];
    for (data, mask) in cases {
        let (logs, _guard) = Logs::start(Level::TRACE);
        let search = finding(&two_documents()).0.log_data(data);
        let mut turn = asking("Sample user question?");
        search.before_run(&mut turn).await.unwrap();
        let events = logs.events();
        let trace = events.iter().find(|event| event.level == Level::TRACE);
        let trace = trace.unwrap();
        let text = format!("{events:?}");
        if let Some(mask) = mask {
            assert_eq!((trace.get("input"), trace.get("output")), (mask, mask));
            assert!(!text.contains("Sample") && !text.contains("Content of"));
        } else {
            assert_eq!(trace.get("input"), "Sample user question?");
            assert!(trace.get("output").contains("Content of Doc1"));
        }
    }
}

#[tokio::test]
async fn invoking_async_on_demand_should_expose_search_tool_async() {
    let normal = "Allows searching for additional information to help answer the user question.";
    let search = || finding(&two_documents());
    let (default, questions) = search();
    let cases = [
        (default.on_demand(), "Search", normal),
        (
            search().0.tool("CustomSearch", "CustomDescription"),
            "CustomSearch",
            "CustomDescription",
        ),
    ];
    for (search, name, description) in cases {
        let mut turn = asking("Q?");
        search.before_run(&mut turn).await.unwrap();
        assert_eq!(turn.input, [Message::user("Q?")]);
        assert_eq!(turn.context().len(), 0);
        let [tool] = &turn.tools[..] else {
            panic!("there is one tool");
        };
        assert_eq!(tool.name(), name);
        assert_eq!(tool.spec().description, description);
        let mut arguments = agent_framework_types::JsonMap::new();
        arguments.insert(
            "userQuestion".to_owned(),
            json!("the question of the model"),
        );
        let answer = tool.invoke(arguments, <_>::default()).await.unwrap();
        assert_eq!(answer[0].as_text(), Some(formatted(None, None).as_str()));
    }
    // Only the model asked, not the start of the run.
    assert_eq!(*questions.lock().unwrap(), ["the question of the model"]);
}

#[tokio::test]
async fn invoking_async_should_not_throw_when_search_fails_async() {
    let (logs, _guard) = Logs::start(Level::TRACE);
    let mut turn = asking("Q?");
    let search = failing(ErrorKind::Other);
    search.before_run(&mut turn).await.unwrap();
    assert_eq!(turn.input, [Message::user("Q?")]);
    assert_eq!((turn.context().len(), turn.tools.len()), (0, 0));
    let events = logs.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].level, Level::ERROR);
}

#[tokio::test]
async fn invoking_async_should_not_throw_when_provider_search_is_canceled_async() {
    let mut turn = asking("Q?");
    let search = failing(ErrorKind::Cancelled);
    search.before_run(&mut turn).await.unwrap();
    assert_eq!(turn.input, [Message::user("Q?")]);
    assert_eq!((turn.context().len(), turn.tools.len()), (0, 0));
}

#[tokio::test]
async fn search_async_should_return_formatted_results_async() {
    for prompts in PROMPTS {
        let search = with_prompts(finding(&two_documents()).0, prompts);
        let text = search.search("Sample user question?").await.unwrap();
        let expected = formatted(prompts.map(|both| both.0), prompts.map(|both| both.1));
        assert_eq!(text, expected);
    }
}

#[tokio::test]
async fn invoking_async_should_use_context_formatter_when_provided_async() {
    let search = finding(&two_documents()).0;
    let search =
        search.format(|found| format!("Custom formatted context with {} results.", found.len()));
    let mut turn = asking("Q?");
    search.before_run(&mut turn).await.unwrap();
    assert_eq!(added(&turn), ["Custom formatted context with 2 results."]);
}

#[tokio::test]
async fn invoking_async_with_raw_representations_context_formatter_can_access_async() {
    struct Payload(&'static str);
    let results =
        ["R1", "R2"].map(|id| TextSearchResult::new("Content").raw(Raw::new(Payload(id))));
    let search = finding(&results).0.format(|found| {
        let ids = found.iter().map(|one| one.raw.get::<Payload>().unwrap().0);
        ids.collect::<Vec<_>>().join(",")
    });
    let mut turn = asking("Q?");
    search.before_run(&mut turn).await.unwrap();
    assert_eq!(added(&turn), ["R1,R2"]);
}

#[tokio::test]
async fn invoking_async_with_no_results_should_return_empty_context_async() {
    let mut turn = asking("Q?");
    finding(&[]).0.before_run(&mut turn).await.unwrap();
    assert_eq!(turn.input, [Message::user("Q?")]);
    assert_eq!(turn.context().len(), 0);
    assert_eq!((turn.instructions.len(), turn.tools.len()), (0, 0));
}

#[tokio::test]
async fn invoking_async_default_filter_excludes_non_external_messages_from_search_input_async() {
    let (search, questions) = finding(&[]);
    let mut turn = mixed(&Session::new());
    search.before_run(&mut turn).await.unwrap();
    assert_eq!(last(&questions), "External message");
}

#[tokio::test]
async fn invoking_async_custom_search_input_filter_overrides_default_async() {
    let (search, questions) = finding(&[]);
    let search = search.search_filter(|message| message.role == Role::SYSTEM);
    let input = [
        Message::user("User message"),
        Message::system("System message"),
    ];
    let mut turn = turn(&Session::new(), input);
    search.before_run(&mut turn).await.unwrap();
    assert_eq!(last(&questions), "System message");
}

#[tokio::test]
async fn invoked_async_default_filter_excludes_non_external_messages_from_storage_async() {
    let (search, questions) = finding(&[]);
    let search = search
        .recent_messages(10)
        .recent_roles([Role::USER, Role::SYSTEM]);
    let session = Session::new();
    finish(&search, mixed(&session), Vec::new()).await;
    ask_in(&search, &session, "Next").await;
    assert_eq!(last(&questions), "External message\nNext");
}

/// The messages of other providers come first here, as the model sees them.
#[tokio::test]
async fn invoked_async_custom_storage_input_filter_overrides_default_async() {
    let (search, questions) = finding(&[]);
    let search = search
        .recent_messages(10)
        .recent_roles([Role::USER, Role::SYSTEM])
        .input_filter(|_| true);
    let session = Session::new();
    finish(&search, mixed(&session), Vec::new()).await;
    ask_in(&search, &session, "Next").await;
    let expected = "From history\nFrom context provider\nExternal message\nNext";
    assert_eq!(last(&questions), expected);
}

fn restored(session: &Session) -> Session {
    let json = serde_json::to_string(session).unwrap();
    serde_json::from_str(&json).unwrap()
}

#[tokio::test]
async fn invoking_async_with_configured_memory_limit_honors_saved_state_async() {
    for (restore, populated, limit) in [false, true]
        .into_iter()
        .flat_map(|restore| [false, true].map(|populated| (restore, populated)))
        .flat_map(|(restore, populated)| [0, 2].map(|limit| (restore, populated, limit)))
    {
        let with_limit = |limit| {
            let (search, questions) = finding(&[]);
            (search.recent_messages(limit), questions)
        };
        let mut session = Session::new();
        if populated {
            run(&with_limit(2).0, &session, talk(["Previous"])).await;
        }
        if restore {
            session = restored(&session);
        }
        let before = session.state().unwrap();
        let (search, questions) = with_limit(limit);
        ask_in(&search, &session, "Current").await;
        let expected = if populated && limit > 0 {
            "Previous\nCurrent"
        } else {
            "Current"
        };
        assert_eq!(last(&questions), expected);
        if limit == 0 {
            // Switched off, it neither reads nor changes what is there.
            run(&search, &session, talk(["Disabled turn"])).await;
            assert_eq!(session.state().unwrap(), before);
            let (search, questions) = with_limit(2);
            ask_in(&search, &session, "Reenabled").await;
            let expected = if populated {
                "Previous\nReenabled"
            } else {
                "Reenabled"
            };
            assert_eq!(last(&questions), expected);
        }
    }
}

fn of_both(limit: usize) -> (TextSearch, Questions) {
    let (search, questions) = finding(&[]);
    let roles = [Role::USER, Role::ASSISTANT];
    (search.recent_messages(limit).recent_roles(roles), questions)
}

#[tokio::test]
async fn invoking_async_with_recent_message_memory_should_include_stored_messages_in_search_input_async()
 {
    let (search, questions) = of_both(3);
    let session = Session::new();
    run(&search, &session, talk(["A", "B", "C", "D"])).await;
    ask_in(&search, &session, "E").await;
    assert_eq!(last(&questions), "B\nC\nD\nE");
}

#[tokio::test]
async fn invoking_async_with_accumulated_memory_across_invocations_should_include_all_up_to_limit_async()
 {
    let (search, questions) = of_both(5);
    let session = Session::new();
    run(&search, &session, talk(["A", "B"])).await;
    run(&search, &session, talk(["C", "D", "E"])).await;
    ask_in(&search, &session, "F").await;
    assert_eq!(last(&questions), "A\nB\nC\nD\nE\nF");
}

#[tokio::test]
async fn invoking_async_with_recent_message_roles_included_should_filter_roles_async() {
    let (search, questions) = finding(&[]);
    let search = search.recent_messages(4).recent_roles([Role::ASSISTANT]);
    let session = Session::new();
    run(&search, &session, talk(["U1", "A1", "U2", "A2"])).await;
    ask_in(&search, &session, "Question?").await;
    assert_eq!(last(&questions), "A1\nA2\nQuestion?");
}

#[tokio::test]
async fn invoked_async_should_persist_messages_to_session_state_bag_async() {
    let session = Session::new();
    run(&of_both(3).0, &session, talk(["M1", "M2", "M3"])).await;
    let state = session.state().unwrap();
    let expected = json!({"recentMessagesText": ["M1", "M2", "M3"]});
    assert_eq!(state[ID], expected);
}

#[tokio::test]
async fn state_bag_roundtrip_restores_messages_async() {
    let session = Session::new();
    run(&of_both(4).0, &session, talk(["A", "B", "C", "D"])).await;
    let (search, questions) = finding(&[]);
    let mut turn = turn(&restored(&session), []);
    let search = search.recent_messages(4);
    search.before_run(&mut turn).await.unwrap();
    assert_eq!(last(&questions), "A\nB\nC\nD");
}

#[tokio::test]
async fn invoking_async_with_empty_state_bag_should_have_no_messages_async() {
    let (search, questions) = finding(&[]);
    let search = search.recent_messages(3);
    let mut turn = turn(&Session::new(), []);
    search.before_run(&mut turn).await.unwrap();
    assert_eq!(last(&questions), "");
}
