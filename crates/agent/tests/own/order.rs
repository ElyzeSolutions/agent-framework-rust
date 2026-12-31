//! The order of the providers around a run.

use std::sync::Arc;

use agent_framework_agent::{EndScope, ForRun, Providers, SaveMode, SessionHistory};
use agent_framework_core::transcript::Origin;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ContextProvider, History, Session, keys};

use crate::support::{Log, Noting, history, providers, run, texts, turn};

const AT_END: SaveMode = SaveMode::AtEnd;

fn mixed(log: &Log) -> Providers {
    providers(vec![
        Arc::new(Noting::new("a", log)),
        Arc::new(history("h", log)),
        Arc::new(Noting::new("b", log)),
    ])
}

#[tokio::test]
async fn providers_run_in_order_before_and_in_the_reverse_order_after() {
    let log = Log::default();
    let session = Session::new();
    run(&mixed(&log), &session, "in", AT_END, EndScope::Run)
        .await
        .unwrap();
    let expected = [
        "a before, sees []",
        "h loads",
        "b before, sees [a h]",
        "b after",
        "h saves in, answer",
        "a after",
    ];
    assert_eq!(log.take(), expected);
}

#[tokio::test]
async fn an_error_before_the_run_stops_the_later_providers() {
    let log = Log::default();
    let mut failing = Noting::new("a", &log);
    failing.fails = true;
    let providers = providers(vec![Arc::new(failing), Arc::new(history("h", &log))]);
    let error = run(&providers, &Session::new(), "in", AT_END, EndScope::Run).await;
    assert_eq!(error.unwrap_err().to_string(), "refused");
    assert_eq!(log.take(), ["a before, sees []"]);
}

#[test]
fn each_provider_needs_an_id_of_its_own() {
    let log = Log::default();
    let with_ids = |one, other| {
        let one: Arc<dyn ContextProvider> = Arc::new(Noting::new(one, &log));
        Providers::new(vec![one, Arc::new(history(other, &log))])
    };
    assert!(with_ids("a", "b").is_ok());
    for (one, other) in [("a", "a"), ("", "a")] {
        let error = with_ids(one, other).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}

#[tokio::test]
async fn a_provider_can_wait_for_the_last_of_several_runs() {
    let log = Log::default();
    let mut once = Noting::new("once", &log);
    once.once = true;
    let providers = providers(vec![
        Arc::new(once),
        Arc::new(Noting::new("each", &log)),
        Arc::new(history("h", &log)),
    ]);
    let after = async |end| {
        run(&providers, &Session::new(), "in", AT_END, end)
            .await
            .unwrap();
        let mut lines = log.take();
        lines.drain(..3);
        lines
    };
    let run = after(EndScope::Run).await;
    assert_eq!(run, ["h saves in, answer", "each after", "once after"]);
    let iteration = after(EndScope::Iteration).await;
    assert_eq!(iteration, ["h saves in, answer", "each after"]);
    assert_eq!(after(EndScope::Turn).await, ["once after"]);
}

#[tokio::test]
async fn a_history_that_the_loop_saves_is_not_saved_after_the_run() {
    let log = Log::default();
    for (mode, loads) in [
        (SaveMode::EachCall, true),
        (SaveMode::EachCallInService, false),
    ] {
        run(&mixed(&log), &Session::new(), "in", mode, EndScope::Run)
            .await
            .unwrap();
        let lines = log.take();
        assert_eq!(lines.contains(&"h loads".to_owned()), loads, "{mode:?}");
        assert!(!lines.iter().any(|line| line.contains("saves")));
        assert!(lines.contains(&"a after".to_owned()));
    }
}

#[test]
fn the_session_keeps_the_messages_when_nobody_else_does() {
    let log = Log::default();
    let ids = |own: &Providers, run| {
        let providers = own.for_run(run);
        let ids = providers.iter().map(|provider| provider.id().to_owned());
        ids.collect::<Vec<_>>()
    };
    let alone = ForRun {
        has_session: true,
        ..ForRun::default()
    };
    let plain = providers(vec![Arc::new(Noting::new("a", &log))]);
    assert_eq!(ids(&plain, alone), [keys::HISTORY, "a"]);
    assert_eq!(ids(&plain, ForRun::default()), ["a"]);
    for (continues, service_keeps) in [(true, false), (false, true)] {
        let kept = ForRun {
            continues,
            service_keeps,
            ..alone
        };
        assert_eq!(ids(&plain, kept), ["a"]);
    }
    // The agent itself did not change.
    assert_eq!(plain.iter().count(), 1);

    let own = providers(vec![Arc::new(history("own", &log))]);
    assert_eq!(ids(&own, alone), ["own"]);
    let audit = providers(vec![Arc::new(history("audit", &log).write_only())]);
    assert_eq!(ids(&audit, alone), [keys::HISTORY, "audit"]);
}

#[tokio::test]
async fn a_session_is_saved_one_time_when_a_write_only_history_has_its_key() {
    let log = Log::default();
    let in_session = History::new(SessionHistory::new()).write_only();
    // This one has the key, and keeps the messages in another place.
    let elsewhere = history(keys::HISTORY, &log).write_only();
    for own in [in_session, elsewhere] {
        let own = providers(vec![Arc::new(own)]).for_run(ForRun {
            has_session: true,
            ..ForRun::default()
        });
        let session = Session::new();
        for input in ["one", "two"] {
            run(&own, &session, input, AT_END, EndScope::Run)
                .await
                .unwrap();
        }
        let loaded = own.load_histories(&session).await.unwrap();
        assert_eq!(loaded.len(), 1);
        let expected = ["one", "answer", "two", "answer"];
        assert_eq!(texts(&loaded[0].1), expected);
    }
}

#[test]
fn the_key_of_the_session_is_for_a_whole_history() {
    let new = |provider: Arc<dyn ContextProvider>| Providers::new(vec![provider]);
    let part = |load, save_input, save_answers| {
        let mut history = History::new(SessionHistory::new());
        history.load = load;
        history.save_input = save_input;
        history.save_answers = save_answers;
        Arc::new(history)
    };
    assert!(new(part(false, true, true)).is_ok());
    assert!(new(part(true, false, true)).is_ok());
    let refused: [Arc<dyn ContextProvider>; 3] = [
        part(false, false, true),
        part(false, true, false),
        Arc::new(Noting::new(keys::HISTORY, &Log::default())),
    ];
    for provider in refused {
        let error = new(provider).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains("in_memory"), "{error}");
    }
}

#[tokio::test]
async fn each_message_knows_where_it_comes_from() {
    let log = Log::default();
    let providers = mixed(&log);
    let mut turn = turn(&Session::new(), "in");
    providers.before_run(&mut turn, AT_END).await.unwrap();
    let transcript = providers.transcript(&turn);
    let entries = transcript.entries().iter();
    let origins: Vec<_> = entries
        .map(|entry| (entry.message.text(), entry.origin.clone()))
        .collect();
    let expected = [
        ("from a".to_owned(), Origin::Context("a".into())),
        ("old of h".to_owned(), Origin::History("h".into())),
        ("from b".to_owned(), Origin::Context("b".into())),
        ("in".to_owned(), Origin::Input),
    ];
    assert_eq!(origins, expected);
}
