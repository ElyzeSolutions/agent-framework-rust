//! Long, damaged and shared histories.

use std::fs;
use std::time::{Duration, Instant};

use agent_framework_agent::{
    ChatAgent, FileHistory, SessionHistory, new_messages, remove_finished_approvals,
};
use agent_framework_core::types::{
    Content, ErrorKind, FunctionCall, FunctionResult, Message, Role,
};
use agent_framework_core::{
    Agent as _, AgentExt as _, ChatOptions, ClientInfo, History, HistoryStore, Session,
    SkipHistories,
};
use agent_framework_testkit::{FakeClient, check_history_rule};
use tempfile::{TempDir, tempdir};

use crate::support::texts;

fn files() -> (TempDir, FileHistory, Session) {
    let folder = tempdir().unwrap();
    let history = FileHistory::new(&folder).unwrap();
    (folder, history, Session::with_id("s"))
}

#[tokio::test]
async fn a_damaged_line_is_an_error_and_the_file_stays() {
    let (_folder, history, session) = files();
    let path = history.path_of("s");
    let good = serde_json::to_string(&Message::user("one")).unwrap();
    let nan = good.replace(
        "\"additional_properties\":{}",
        "\"additional_properties\":{\"x\":NaN}",
    );
    let damaged = [
        nan.as_str(),
        "{\"type\":\"message\"",
        "{\"type\":\"message\",\"role\":\"user\",\"contents\":[1]}",
        "null",
    ];
    for line in damaged {
        let file = format!("{good}\n{line}\n");
        fs::write(&path, &file).unwrap();
        let error = history.load(&session).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
        assert!(error.to_string().contains(" 2 "), "{error}");
        let new = [Message::user("new")];
        history.save(&session, &new).await.unwrap_err();
        assert_eq!(fs::read_to_string(&path).unwrap(), file);
    }
}

#[tokio::test]
async fn a_file_without_its_last_line_break_does_not_mix_two_messages() {
    let (_folder, history, session) = files();
    let old = serde_json::to_string(&Message::user("old")).unwrap();
    fs::write(history.path_of("s"), old).unwrap();
    let new = [Message::assistant("new")];
    history.save(&session, &new).await.unwrap();
    let loaded = history.load(&session).await.unwrap();
    assert_eq!(texts(&loaded), ["old", "new"]);
}

#[tokio::test]
async fn messages_that_compaction_took_out_stay_in_the_session() {
    let session = Session::new();
    let messages = [
        Message::user("keep"),
        Message::assistant("skip").with_property("_excluded", true),
        Message::assistant("again").with_property("_excluded", false),
    ];
    let history = SessionHistory::new().skip_excluded();
    history.save(&session, &messages).await.unwrap();
    let loaded = history.load(&session).await.unwrap();
    assert_eq!(texts(&loaded), ["keep", "again"]);
    let all = SessionHistory::new().load(&session).await.unwrap();
    assert_eq!(all, messages);
}

#[tokio::test]
async fn sessions_do_not_share_a_history() {
    let (_folder, history, _) = files();
    let sessions = ["a/b", "a\\b", "A/B", "a"].map(Session::with_id);
    for session in &sessions {
        let message = [Message::user(session.id())];
        history.save(session, &message).await.unwrap();
    }
    for session in &sessions {
        let loaded = history.load(session).await.unwrap();
        assert_eq!(texts(&loaded), [session.id()]);
    }
}

#[tokio::test]
async fn a_link_out_of_the_folder_is_refused() {
    let (folder, history, session) = files();
    let outside = tempdir().unwrap();
    let target = outside.path().join("other.jsonl");
    fs::write(&target, "").unwrap();
    agent_framework_testkit::symlink(&target, history.path_of("s")).unwrap();
    let new = [Message::user("new")];
    for error in [
        history.load(&session).await.err(),
        history.save(&session, &new).await.err(),
    ] {
        let error = error.unwrap().to_string();
        assert!(error.contains("escaped storage directory"), "{error}");
    }
    assert_eq!(fs::read_to_string(target).unwrap(), "");
    drop(folder);
}

#[tokio::test]
async fn a_save_that_nobody_waits_for_ends_in_one_piece() {
    let (_folder, history, session) = files();
    for number in 0..20 {
        let new = [Message::user(format!("{number}")), Message::assistant("ok")];
        let save = history.save(&session, &new);
        // The caller goes away in the middle.
        let _ = tokio::time::timeout(Duration::from_micros(number * 20), save).await;
    }
    let loaded = history.load(&session).await.unwrap();
    assert_eq!(loaded.len() % 2, 0);
    for pair in loaded.chunks(2) {
        assert_eq!(pair[1].text(), "ok");
    }
}

/// Runs the work, and checks that it does not take minutes. A quadratic way needs some billion steps here.
fn quickly<T>(work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let value = work();
    assert!(start.elapsed() < Duration::from_secs(30));
    value
}

#[test]
fn equal_messages_in_a_long_history_take_linear_time() {
    let stored = vec![Message::user("yes"); 50_000];
    let mut incoming = stored.clone();
    incoming[25_000] = Message::assistant("no");
    // The end of the stored ones is the start of the new ones.
    let new = quickly(|| new_messages(&stored, &incoming));
    assert_eq!(new.len(), 25_000);
    incoming[25_000] = Message::user("yes");
    incoming.push(Message::assistant("new"));
    assert_eq!(quickly(|| new_messages(&stored, &incoming)).len(), 1);
}

/// A program can put an old call with its result behind a new question. The question and the new answer must not get lost.
#[test]
fn a_new_question_before_a_known_result_stays() {
    let mut call = FunctionCall::new("call-1", "lookup", "{}");
    call.id = Some("fc-1".to_owned());
    let mut result = FunctionResult::new("call-1", vec!["found".into()]);
    result.id = Some("fc-1".to_owned());
    let pair = [
        Message::new(Role::ASSISTANT, vec![call.into()]),
        Message::tool(vec![result.into()]),
    ];
    let run = |question: &str, answer: &str| -> Vec<Message> {
        let (question, answer) = (Message::user(question), Message::assistant(answer));
        [
            vec![question.with_id(answer.text())],
            pair.to_vec(),
            vec![answer],
        ]
        .concat()
    };
    let stored = run("first?", "one");
    let next = run("second?", "two");
    assert_eq!(new_messages(&stored, &next), next);
    // Also behind the complete first run, or behind its start when the answer of the store got lost.
    let all = [&stored[..], &next].concat();
    assert_eq!(new_messages(&stored, &all), next);
    let again = [&stored[..3], &next].concat();
    assert_eq!(new_messages(&stored, &again), next);
    // The same question again is the same run.
    assert_eq!(new_messages(&stored, &stored[..3]), []);
}

#[test]
fn many_approvals_take_linear_time() {
    let round = |number: usize| {
        let call = Content::function_call("same", "f", "{}");
        let request = Content::approval_request(format!("a{number}"), call.clone());
        let decision = request.to_approval_response(true).unwrap();
        [
            Message::new(Role::ASSISTANT, vec![call, request]),
            Message::new(Role::USER, vec![decision]),
            Message::tool(vec![Content::function_result("same", "done")]),
        ]
    };
    let messages: Vec<_> = (0..30_000).flat_map(round).collect();
    let left = quickly(|| remove_finished_approvals(messages));
    assert_eq!(left.len(), 60_000);
}

#[tokio::test]
async fn a_long_session_does_not_make_a_save_slower() {
    let session = Session::new();
    let history = SessionHistory::new();
    let long = "x".repeat(500);
    let start = Instant::now();
    for number in 0..10_000 {
        let turn = [
            Message::user(format!("{number} {long}")),
            Message::assistant(long.as_str()),
        ];
        history.save(&session, &turn).await.unwrap();
    }
    assert!(start.elapsed() < Duration::from_secs(30));
    assert_eq!(history.load(&session).await.unwrap().len(), 20_000);
}

/// The two stores that can hide what compaction took out.
fn hiding() -> (TempDir, Session, [Box<dyn HistoryStore>; 2]) {
    let (folder, file, session) = files();
    let stores: [Box<dyn HistoryStore>; 2] = [
        Box::new(SessionHistory::new().skip_excluded()),
        Box::new(file.skip_excluded()),
    ];
    (folder, session, stores)
}

fn taken_out(text: &str) -> Message {
    Message::assistant(text).with_property("_excluded", true)
}

#[tokio::test]
async fn a_replay_of_the_visible_history_adds_only_the_new_messages() {
    let (_folder, session, stores) = hiding();
    let first = [
        Message::user("question"),
        taken_out("draft"),
        Message::assistant("answer"),
        taken_out("late draft"),
    ];
    for store in stores {
        store.save(&session, &first).await.unwrap();
        for text in ["next", "last"] {
            let mut replay = store.load(&session).await.unwrap();
            replay.push(Message::user(text));
            store.save(&session, &replay).await.unwrap();
            assert_eq!(store.load(&session).await.unwrap(), replay);
        }
        // Only the end of the visible history.
        let end = ["next".into(), "last".into(), Message::assistant("done")];
        store.save(&session, &end).await.unwrap();
        let loaded = store.load(&session).await.unwrap();
        assert_eq!(
            texts(&loaded),
            ["question", "answer", "next", "last", "done"]
        );
    }
}

#[tokio::test]
async fn a_replay_of_the_complete_history_adds_only_the_new_messages() {
    let (_folder, session, stores) = hiding();
    let mut all = vec![
        Message::user("question"),
        taken_out("draft"),
        Message::assistant("answer"),
    ];
    for store in stores {
        store.save(&session, &all).await.unwrap();
        let old = all.len();
        all.push(Message::user("next"));
        store.save(&session, &all).await.unwrap();
        all.truncate(old);
        let loaded = store.load(&session).await.unwrap();
        assert_eq!(texts(&loaded), ["question", "answer", "next"]);
    }
}

#[tokio::test]
async fn a_repeated_word_of_a_person_stays_when_the_answer_before_it_is_hidden() {
    let (_folder, session, stores) = hiding();
    for store in stores {
        let first = [Message::user("yes"), taken_out("ok")];
        store.save(&session, &first).await.unwrap();
        store.save(&session, &["yes".into()]).await.unwrap();
        let loaded = store.load(&session).await.unwrap();
        assert_eq!(texts(&loaded), ["yes", "yes"]);
    }
}

#[tokio::test]
async fn a_history_gives_back_what_it_accepts() {
    check_history_rule(SessionHistory::new, Session::new()).await;
    check_history_rule(|| SessionHistory::new().skip_excluded(), Session::new()).await;
    let (_folder, history, session) = files();
    check_history_rule(|| history.clone(), session).await;
    let (_folder, history, session) = files();
    check_history_rule(|| history.clone().skip_excluded(), session).await;
}

/// A host asks who keeps the messages.
#[test]
fn an_agent_tells_who_keeps_the_messages() {
    let (_folder, files, _) = files();
    let own = ChatOptions {
        store: Some(true),
        ..ChatOptions::default()
    };
    let build = ChatAgent::builder(FakeClient::default()).options(&own);
    let build = build.provider(History::new(SessionHistory::new()));
    let build = build.provider(History::new(files).write_only());
    let setup = build.build().unwrap().setup().unwrap();

    assert!(!setup.service_stores);
    assert!(setup.service_keeps(&ChatOptions::default()));
    let stateless = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    assert!(!setup.service_keeps(&stateless));
    assert!(setup.saves_outside());
    let histories = setup.histories.iter();
    let facts: Vec<_> = histories
        .map(|one| (one.loads, one.saves, one.in_session))
        .collect();
    assert_eq!(facts, [(true, true, true), (false, true, false)]);
}

/// A host can know that the service has the conversation. Then nothing is loaded, and only a copy is written.
#[tokio::test]
async fn a_run_can_go_without_the_histories_that_load() {
    let client = FakeClient::default();
    let (main, copy) = (
        SessionHistory::with_id("main"),
        SessionHistory::with_id("copy"),
    );
    let agent = ChatAgent::builder(client.clone())
        .provider(History::new(main.clone()))
        .provider(History::new(copy.clone()).write_only())
        .build()
        .unwrap();
    let session = Session::new();
    agent.run("one").session(&session).await.unwrap();
    let run = agent.run("two").session(&session).value(SkipHistories);
    run.await.unwrap();
    assert_eq!(client.requests()[1].messages.visible().count(), 1);
    assert_eq!(main.load(&session).await.unwrap().len(), 2);
    assert_eq!(copy.load(&session).await.unwrap().len(), 4);
    agent.run("three").session(&session).await.unwrap();
    assert_eq!(client.requests()[2].messages.visible().count(), 3);
}

#[test]
fn an_agent_says_if_its_service_keeps_the_conversation() {
    let of = |store| ChatOptions {
        store,
        ..ChatOptions::default()
    };
    for by_default in [false, true] {
        let info = ClientInfo {
            stores_by_default: by_default,
            ..ClientInfo::default()
        };
        for own in [None, Some(false), Some(true)] {
            let client = FakeClient::default().with_info(info.clone());
            let agent = ChatAgent::builder(client)
                .options(&of(own))
                .build()
                .unwrap();
            for of_run in [None, Some(false), Some(true)] {
                let expected = of_run.or(own).unwrap_or(by_default);
                assert_eq!(agent.service_keeps(&of(of_run)), Some(expected));
            }
        }
    }
}
