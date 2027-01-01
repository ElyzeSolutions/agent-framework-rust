//! What goes into a file comes back as it was, or it is an error before anything is lost.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_agent::files::MoveFile;
use agent_framework_agent::{
    EndScope, FileHistory, FileSessionStore, SaveMode, SessionKey, SessionStore,
};
use agent_framework_core::types::{Content, ErrorKind, Message, Result};
use agent_framework_core::{History, HistoryStore, Session};
use futures_util::future::join_all;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use crate::support::{providers, run, texts};

fn files() -> (TempDir, FileHistory, FileSessionStore) {
    let folder = tempdir().unwrap();
    let history = FileHistory::new(&folder).unwrap();
    let store = FileSessionStore::new(&folder).unwrap();
    (folder, history, store)
}

fn key() -> SessionKey {
    SessionKey::new("s").unwrap()
}

/// A session file with this JSON as the value `x`.
fn snapshot(x: &str) -> String {
    format!(
        r#"{{"type":"session","session_id":"s","service_session_id":null,"state":{{"x":{x}}},"version":"1.0"}}"#
    )
}

/// Lists inside each other.
fn deep(lists: usize) -> Value {
    (0..lists).fold(json!("x"), |inner, _| json!([inner]))
}

#[tokio::test]
async fn what_nobody_can_read_again_is_not_saved() {
    let (_folder, history, store) = files();
    let session = Session::with_id("s");
    let old = [Message::user("old")];
    history.save(&session, &old).await.unwrap();
    let (mut messages, mut sessions) = (0, 0);
    for lists in 100..140 {
        // The good message goes before the bad one: both are saved, or none.
        let new = [
            Message::assistant(format!("{lists}")),
            Message::user("deep").with_property("x", deep(lists)),
        ];
        let before = history.load(&session).await.unwrap().len();
        let added = match history.save(&session, &new).await {
            Ok(()) => 2,
            Err(error) => {
                assert_eq!(error.kind(), ErrorKind::Storage);
                0
            }
        };
        let loaded = history.load(&session).await.unwrap();
        assert_eq!(loaded.len(), before + added, "{lists}");
        messages += added;

        session.set("x", deep(lists));
        let is_saved = store.save(&key(), &session).await.is_ok();
        let loaded = store.load(&key()).await.unwrap().unwrap();
        let is_same = loaded.get("x").unwrap() == Some(deep(lists));
        assert_eq!(is_same, is_saved, "{lists}");
        sessions += usize::from(is_saved);
    }
    // The file of a session has two maps around the value, and a line of a history too. Each history has the same smaller limit.
    assert_eq!((messages, sessions), (2 * 19, 26));
}

#[tokio::test]
async fn a_number_never_changes_without_an_error() {
    let (_folder, history, store) = files();
    let path = store.path_of(&key()).unwrap();
    let line = |x: &str| {
        format!(
            r#"{{"type":"message","role":"user","contents":[],"additional_properties":{{"x":{x}}}}}"#
        )
    };
    let session = Session::with_id("s");
    let good = [
        "18446744073709551615",
        "-9223372036854775808",
        "0.1",
        "-0.0",
        "5e-324",
        "1.7976931348623157e+308",
        "1.1805916207174113e+21",
        "123456789012345678901.5",
        // A number in a text is no number.
        r#""18446744073709551616""#,
        r#"["\"18446744073709551616","\\"]"#,
    ];
    for number in good {
        fs::write(&path, snapshot(number)).unwrap();
        let loaded = store.load(&key()).await.unwrap().unwrap();
        store.save(&key(), &loaded).await.unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let [saved, first]: [Value; 2] =
            [&text, &snapshot(number)].map(|text| serde_json::from_str(text).unwrap());
        assert_eq!(saved, first);
        fs::write(history.path_of("s"), line(number)).unwrap();
        assert_eq!(history.load(&session).await.unwrap().len(), 1);
    }
    // Python writes these. `serde_json` makes floats of them.
    let large = [
        "18446744073709551616",
        "-9223372036854775809",
        "[1,1180591620717411303424]",
        r#"{"\\":"\"","y":1180591620717411303424}"#,
    ];
    for number in large {
        fs::write(&path, snapshot(number)).unwrap();
        let error = store.load(&key()).await.unwrap_err().to_string();
        assert!(error.contains("Failed to restore session state"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), snapshot(number));
        fs::write(history.path_of("s"), line(number)).unwrap();
        let error = history.load(&session).await.unwrap_err().to_string();
        assert!(error.contains("history line 1"), "{error}");
    }
}

#[tokio::test]
async fn floats_are_the_same_after_a_file() {
    let (_folder, history, store) = files();
    let session = Session::with_id("s");
    // All kinds of floats: the bits come from a simple random generator.
    let mut bits = 1_u64;
    let floats: Vec<f64> = std::iter::repeat_with(|| {
        bits = bits.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        f64::from_bits(bits ^ bits >> 29)
    })
    .filter(|float| float.is_finite())
    .take(20_000)
    .collect();
    session.set("floats", floats.clone());
    store.save(&key(), &session).await.unwrap();
    let loaded = store.load(&key()).await.unwrap().unwrap();
    let loaded: Vec<f64> = loaded.get("floats").unwrap().unwrap();
    let to_bits = |list: &[f64]| list.iter().map(|float| float.to_bits()).collect::<Vec<_>>();
    assert_eq!(to_bits(&loaded), to_bits(&floats));

    // Else the same message would be saved two times.
    let result = Content::function_result("c", "r").with_property("floats", json!(floats));
    let message = [Message::tool(vec![result])];
    for _ in 0..2 {
        history.save(&session, &message).await.unwrap();
    }
    assert_eq!(history.load(&session).await.unwrap(), message);
}

#[tokio::test]
async fn saves_of_one_task_stay_in_order() {
    let (_folder, history, store) = files();
    let session = Session::with_id("s");
    let messages: Vec<_> = (0..50)
        .map(|number| [Message::user(format!("{number}"))])
        .collect();
    let saves = messages.iter().map(|one| history.save(&session, one));
    let saved: Result<Vec<()>> = join_all(saves).await.into_iter().collect();
    saved.unwrap();
    let expected: Vec<_> = (0..50).map(|number| number.to_string()).collect();
    assert_eq!(texts(&history.load(&session).await.unwrap()), expected);

    let sessions: Vec<_> = (0..50)
        .map(|number| Session::with_id(format!("{number}")))
        .collect();
    let key = key();
    let saves = sessions.iter().map(|one| store.save(&key, one));
    let saved: Result<Vec<()>> = join_all(saves).await.into_iter().collect();
    saved.unwrap();
    assert_eq!(store.load(&key).await.unwrap().unwrap().id(), "49");
}

#[tokio::test]
async fn a_save_that_waited_does_not_bring_an_old_state_back() {
    /// Changes the session while the first save has the file.
    struct Change(Session, AtomicU32);
    impl MoveFile for Change {
        fn move_file(&self, from: &Path, to: &Path) -> io::Result<()> {
            if self.1.fetch_add(1, Ordering::SeqCst) == 0 {
                self.0.set("x", 2);
            }
            fs::rename(from, to)
        }
    }
    let (_folder, _, store) = files();
    let session = Session::with_id("s");
    session.set("x", 1);
    let store = store.with_mover(Change(session.clone(), AtomicU32::new(0)));
    let key = key();
    let (one, two) = (store.save(&key, &session), store.save(&key, &session));
    for saved in join_all([one, two]).await {
        saved.unwrap();
    }
    let loaded = store.load(&key).await.unwrap().unwrap();
    assert_eq!(loaded.get("x").unwrap(), Some(2));
}

#[tokio::test]
async fn two_histories_can_use_one_folder() {
    let (_folder, history, _) = files();
    let audit = History::new(history.clone().with_id("audit")).write_only();
    let own = providers(vec![
        Arc::new(History::new(history.clone())),
        Arc::new(audit),
    ]);
    let session = Session::with_id("s");
    for input in ["one", "two"] {
        run(&own, &session, input, SaveMode::AtEnd, EndScope::Run)
            .await
            .unwrap();
    }
    let loaded = history.load(&session).await.unwrap();
    assert_eq!(texts(&loaded), ["one", "answer", "two", "answer"]);
}

#[tokio::test]
async fn a_corrupt_session_stays_when_it_cannot_go_aside() {
    struct Refuse;
    impl MoveFile for Refuse {
        fn move_file(&self, _: &Path, _: &Path) -> io::Result<()> {
            Err(io::Error::other("refused"))
        }
    }
    let (_folder, _, store) = files();
    let path = store.path_of(&key()).unwrap();
    for corrupt in ["", "{", "{}x", &snapshot("NaN"), "\u{feff}{}"] {
        fs::write(&path, corrupt).unwrap();
        let store = store.clone().with_mover(Refuse);
        let error = store.load(&key()).await.unwrap_err().to_string();
        assert!(error.contains("could not be quarantined"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);
        // With a normal file system it goes aside.
        let store = FileSessionStore::new(path.parent().unwrap()).unwrap();
        let error = store.load(&key()).await.unwrap_err().to_string();
        assert!(error.contains("quarantined to"), "{error}");
        assert!(!path.exists());
    }
}

/// Another program can save a good session between the last look at the corrupt file and its move. That session is not lost.
#[tokio::test]
async fn a_good_session_never_goes_aside_as_a_corrupt_one() {
    /// Another program saves directly before the move, and with `true` once more behind it.
    struct Late(bool);
    impl MoveFile for Late {
        fn move_file(&self, from: &Path, to: &Path) -> io::Result<()> {
            fs::write(from, snapshot("1"))?;
            fs::rename(from, to)?;
            if self.0 {
                fs::write(from, snapshot("2"))?;
            }
            Ok(())
        }
    }
    for saves_again in [false, true] {
        let (_folder, _, store) = files();
        let path = store.path_of(&key()).unwrap();
        fs::write(&path, "{").unwrap();
        let late = store.clone().with_mover(Late(saves_again));
        let error = late.load(&key()).await.unwrap_err().to_string();
        assert!(error.contains("changed while being read; retry"), "{error}");
        let loaded = store.load(&key()).await.unwrap().unwrap();
        let newest = if saves_again { 2 } else { 1 };
        assert_eq!(loaded.get("x").unwrap(), Some(newest));
        let names = fs::read_dir(path.parent().unwrap()).unwrap();
        let names = names.map(|one| one.unwrap().file_name().into_string().unwrap());
        let aside = names.filter(|name| name.contains("corrupt"));
        assert_eq!(aside.count(), 0);
    }
}

mod links {
    use super::*;

    /// Only Unix has a pipe with a name in a folder.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_corrupt_session_that_somebody_replaced_does_not_go_aside() {
        use std::process::Command;
        use std::time::Duration;

        let (_folder, _, store) = files();
        let path = store.path_of(&key()).unwrap();
        // Each read of a pipe gives something else.
        let made = Command::new("mkfifo").arg(&path).status().unwrap();
        assert!(made.success());
        let pipe = path.clone();
        std::thread::spawn(move || {
            fs::write(&pipe, "{old").unwrap();
            // The reader sees the end of the first text now.
            std::thread::sleep(Duration::from_millis(300));
            fs::write(&pipe, "{new").unwrap();
        });
        let key = key();
        let load = tokio::time::timeout(Duration::from_secs(20), store.load(&key));
        let error = load.await.unwrap().unwrap_err().to_string();
        assert!(error.contains("changed while being read"), "{error}");
        assert!(path.exists());
    }

    #[tokio::test]
    async fn no_work_on_a_session_follows_a_link() {
        let (folder, _, store) = files();
        let target = folder.path().join("other.json");
        fs::write(&target, "mine").unwrap();
        let link = store.path_of(&key()).unwrap();
        agent_framework_testkit::symlink(&target, &link).unwrap();
        for error in [
            store.load(&key()).await.err(),
            store.save(&key(), &Session::new()).await.err(),
            store.delete(&key()).await.err(),
        ] {
            let error = error.unwrap().to_string();
            assert!(error.contains("escaped storage directory"), "{error}");
        }
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(target).unwrap(), "mine");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn two_names_of_one_history_do_not_write_at_the_same_time() {
        let (_folder, history, _) = files();
        for round in 0..100 {
            let [real, link] = ["real", "link"].map(|name| format!("{name}{round}"));
            let old = [Message::system("x".repeat(100_000))];
            let session = Session::with_id(real.as_str());
            history.save(&session, &old).await.unwrap();
            let target = history.path_of(&real);
            agent_framework_testkit::symlink(target, history.path_of(&link)).unwrap();
            // The same message two times. The second save finds it, when it waits for the first one.
            let saves = [real, link].map(|id| {
                let history = history.clone();
                let new = [Message::assistant("new")];
                tokio::spawn(async move { history.save(&Session::with_id(id), &new).await })
            });
            for save in saves {
                save.await.unwrap().unwrap();
            }
            assert_eq!(history.load(&session).await.unwrap().len(), 2);
        }
    }
}
