//! What a history saves, and what it never saves.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::{EndScope, SaveMode, SavedPart, SessionHistory};
use agent_framework_core::types::{AgentResponse, Content, Error, ErrorKind, Message, Role};
use agent_framework_core::{ContextProvider, History, SaveContext, Session};

use crate::support::{Log, Noting, history, providers, run, texts, turn};

const AT_END: SaveMode = SaveMode::AtEnd;

#[tokio::test]
async fn a_run_that_fails_does_not_change_the_history() {
    let session = Session::new();
    let agent = providers(vec![Arc::new(History::new(SessionHistory::new()))]);
    run(&agent, &session, "one", AT_END, EndScope::Run)
        .await
        .unwrap();
    let before = session.state().unwrap();

    // The model fails here, so nobody calls `after_run`.
    let mut failed = turn(&session, "two");
    agent.before_run(&mut failed, AT_END).await.unwrap();
    drop(failed);
    assert_eq!(session.state().unwrap(), before);

    run(&agent, &session, "two", AT_END, EndScope::Run)
        .await
        .unwrap();
    let loaded = agent.load_histories(&session).await.unwrap();
    let expected = ["one", "answer", "two", "answer"];
    assert_eq!(texts(&loaded[0].1), expected);
}

#[tokio::test]
async fn a_loaded_history_is_never_saved_again() {
    let log = Log::default();
    let saves = async |context: SaveContext| {
        let mut audit = history("audit", &log).write_only();
        audit.save_context = context.clone();
        let mut own = history("own", &log);
        own.save_context = context;
        let list: Vec<Arc<dyn ContextProvider>> = vec![
            Arc::new(own),
            Arc::new(audit),
            Arc::new(Noting::new("rag", &log)),
        ];
        run(
            &providers(list),
            &Session::new(),
            "in",
            AT_END,
            EndScope::Run,
        )
        .await
        .unwrap();
        let mut lines = log.take();
        lines.retain(|line| line.contains("saves"));
        lines
    };
    let all = saves(SaveContext::All).await;
    let expected = [
        "audit saves from rag, in, answer",
        "own saves from rag, in, answer",
    ];
    assert_eq!(all, expected);
    // A program can want the messages of another history. It gives the name of it.
    let named = saves(SaveContext::Of(vec!["own".to_owned()])).await;
    let expected = ["audit saves old of own, in, answer", "own saves in, answer"];
    assert_eq!(named, expected);
}

#[tokio::test]
async fn each_model_call_is_saved_in_all_histories() {
    let log = Log::default();
    let mut answers = history("answers", &log);
    answers.save_input = false;
    let agent = providers(vec![Arc::new(history("all", &log)), Arc::new(answers)]);
    let (input, answer) = ([Message::user("in")], [Message::assistant("out")]);
    let part = SavedPart {
        input: &input,
        answer: &answer,
        ..SavedPart::default()
    };
    let saved = AtomicUsize::new(0);
    let input_saved = || {
        saved.fetch_add(1, Ordering::SeqCst);
        Ok(())
    };
    let session = Session::new();
    let save = agent.save_histories(&session, part, &input_saved);
    save.await.unwrap();
    assert_eq!(log.take(), ["answers saves out", "all saves in, out"]);
    assert_eq!(saved.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_agent_hears_when_the_input_of_a_run_is_saved() {
    let log = Log::default();
    let mut answers = history("answers", &log);
    answers.save_input = false;
    let agent = providers(vec![
        Arc::new(Noting::new("a", &log)),
        Arc::new(history("all", &log)),
        Arc::new(answers),
    ]);
    let answer = AgentResponse::new(vec![Message::assistant("out")]);
    let turn = turn(&Session::new(), "in").finish(answer);
    let input_saved = || {
        log.add("input saved".to_owned());
        Ok(())
    };
    let end = agent.after_run(&turn, AT_END, EndScope::Run, &input_saved);
    end.await.unwrap();
    let expected = [
        "answers saves out",
        "all saves in, out",
        "input saved",
        "a after",
    ];
    assert_eq!(log.take(), expected);
}

#[tokio::test]
async fn an_empty_part_calls_no_store() {
    let log = Log::default();
    let agent = providers(vec![Arc::new(history("h", &log))]);
    let nothing = SavedPart::default();
    let session = Session::new();
    let save = agent.save_histories(&session, nothing, &|| Ok(()));
    save.await.unwrap();
    assert_eq!(log.take().len(), 0);
}

#[tokio::test]
async fn an_error_after_a_save_comes_to_the_caller() {
    let log = Log::default();
    let agent = providers(vec![
        Arc::new(history("one", &log)),
        Arc::new(history("two", &log)),
    ]);
    let input = [Message::user("in")];
    let part = SavedPart {
        input: &input,
        ..SavedPart::default()
    };
    let refuse = || Err(Error::new(ErrorKind::Storage, "stop"));
    let error = agent.save_histories(&Session::new(), part, &refuse).await;
    assert_eq!(error.unwrap_err().to_string(), "stop");
    // The session forgets the run when both have it.
    assert_eq!(log.take(), ["two saves in", "one saves in"]);
}

#[tokio::test]
async fn a_state_with_a_wrong_form_is_an_error_and_stays() {
    let session = Session::new();
    session.set("in_memory", serde_json::json!({"messages": "broken"}));
    let agent = providers(vec![Arc::new(History::new(SessionHistory::new()))]);
    let error = agent
        .before_run(&mut turn(&session, "in"), AT_END)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    let state = session.state().unwrap();
    assert_eq!(state["in_memory"]["messages"], "broken");
}

#[tokio::test]
async fn the_state_of_another_version_stays_and_an_old_proof_goes() {
    let session = Session::new();
    let old = serde_json::json!({
        "messages": [],
        "new_in_python": {"a": 1},
        "_agent_framework_service_history_coverage": {"fingerprint": "x"},
    });
    session.set("in_memory", old);
    let agent = providers(vec![Arc::new(History::new(SessionHistory::new()))]);
    run(&agent, &session, "in", AT_END, EndScope::Run)
        .await
        .unwrap();
    let state = &session.state().unwrap()["in_memory"];
    assert_eq!(state["new_in_python"]["a"], 1);
    assert_eq!(state["messages"].as_array().unwrap().len(), 2);
    let coverage = "_agent_framework_service_history_coverage";
    assert!(state.get(coverage).is_none());
}

#[tokio::test]
async fn answered_questions_do_not_go_to_the_model_and_stay_in_the_history() {
    let call = Content::function_call("c", "f", "{}");
    let request = Content::approval_request("a", call.clone());
    let decision = request.to_approval_response(true).unwrap();
    let saved = [
        Message::new(Role::ASSISTANT, vec![call, request]),
        Message::new(Role::USER, vec![decision]),
        Message::tool(vec![Content::function_result("c", "done")]),
    ];
    let session = Session::new();
    let agent = providers(vec![Arc::new(History::new(SessionHistory::new()))]);
    let part = SavedPart {
        input: &saved,
        ..SavedPart::default()
    };
    let save = agent.save_histories(&session, part, &|| Ok(()));
    save.await.unwrap();
    let loaded = agent.load_histories(&session).await.unwrap();
    let counts: Vec<_> = loaded[0].1.iter().map(|one| one.contents.len()).collect();
    assert_eq!(counts, [1, 1]);
    let state = session.state().unwrap();
    let messages = state["in_memory"]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
}

#[test]
fn the_futures_can_move_between_threads() {
    fn check(_: impl Send) {}
    let agent = providers(vec![]);
    let session = Session::new();
    let mut one = turn(&session, "in");
    check(agent.before_run(&mut one, AT_END));
    check(agent.save_histories(&session, SavedPart::default(), &|| Ok(())));
}
