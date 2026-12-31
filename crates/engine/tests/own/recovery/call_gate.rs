//! The saves of single model calls behind the gates of a call and of a run.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_engine::{HeldAnswer, SaveGate};

use super::call;

/// The names of the saves, in the order in which they ran.
#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<&'static str>>>);

impl Notes {
    fn all(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }

    fn add(&self, name: &'static str) {
        self.0.lock().unwrap().push(name);
    }
}

/// One checked model call in a run: a save of the question and one of the answer.
async fn model_call(
    around: Option<&SaveGate>,
    run: &SaveGate,
    notes: &Notes,
    names: [&'static str; 2],
    answer: Content,
) {
    let gate = around.map_or_else(SaveGate::new, |outer| SaveGate::inside(outer.clone()));
    let mut held = gate.hold().unwrap();
    let note = |name| {
        let notes = notes.clone();
        async move {
            notes.add(name);
            Ok(())
        }
    };
    gate.save(note(names[0])).await.unwrap();
    let answer = HeldAnswer::call(vec![Message::new(Role::ASSISTANT, vec![answer])]);
    gate.save_answer(answer, note(names[1])).await.unwrap();
    held.release_call(run).await.unwrap();
}

#[tokio::test]
async fn only_the_last_answer_waits_for_the_check_of_the_run() {
    for is_allowed in [true, false] {
        let (run, notes) = (SaveGate::new(), Notes::default());
        let mut held = run.hold().unwrap();
        model_call(None, &run, &notes, ["q1", "calls"], call("1", "lookup")).await;
        model_call(None, &run, &notes, ["q2", "text"], Content::text("done")).await;
        assert_eq!(notes.all(), ["q1", "calls", "q2"]);
        if is_allowed {
            held.release().await.unwrap();
        }
        drop(held);
        let expected: &[_] = if is_allowed {
            &["q1", "calls", "q2", "text"]
        } else {
            &["q1", "calls", "q2"]
        };
        assert_eq!(notes.all(), expected);
    }
}

/// The run went on after the text, so it is in the history before the next question.
#[tokio::test]
async fn a_text_that_was_not_the_last_one_is_saved_in_its_place() {
    let (run, notes) = (SaveGate::new(), Notes::default());
    let held = run.hold().unwrap();
    let other = {
        let notes = notes.clone();
        async move {
            notes.add("other");
            Ok(())
        }
    };
    run.save(other).await.unwrap();
    model_call(None, &run, &notes, ["q1", "one"], Content::text("one")).await;
    run.release_ends().await.unwrap();
    model_call(None, &run, &notes, ["q2", "two"], Content::text("two")).await;
    drop(held);
    assert_eq!(notes.all(), ["q1", "one", "q2"]);
}

/// The check of the run is over, and it did not see this text.
#[tokio::test]
async fn a_text_that_comes_too_late_is_forgotten() {
    let (run, notes) = (SaveGate::new(), Notes::default());
    drop(run.hold().unwrap());
    model_call(None, &run, &notes, ["q", "text"], Content::text("late")).await;
    assert_eq!(notes.all(), ["q"]);
}

/// A check around the run has the last word. A check around the model call comes before the one of the run.
#[tokio::test]
async fn the_gates_around_both_decide_too() {
    let (outer, notes) = (SaveGate::new(), Notes::default());
    let run = SaveGate::inside(outer.clone());
    let (mut around, mut held) = (outer.hold().unwrap(), run.hold().unwrap());
    model_call(
        Some(&outer),
        &run,
        &notes,
        ["q", "text"],
        Content::text("x"),
    )
    .await;
    // The answer is still at the run: the gate around both has only the question.
    around.release().await.unwrap();
    assert_eq!(notes.all(), ["q"]);
    held.release().await.unwrap();
    assert_eq!(notes.all(), ["q", "text"]);

    for is_allowed in [true, false] {
        let (own, run, notes) = (SaveGate::new(), SaveGate::new(), Notes::default());
        let (mut before, mut held) = (own.hold().unwrap(), run.hold().unwrap());
        model_call(Some(&own), &run, &notes, ["q", "text"], Content::text("x")).await;
        assert_eq!(notes.all(), [""; 0]);
        if is_allowed {
            before.release().await.unwrap();
            assert_eq!(notes.all(), ["q"]);
        }
        drop(before);
        held.release().await.unwrap();
        let expected: &[_] = if is_allowed { &["q", "text"] } else { &[] };
        assert_eq!(notes.all(), expected);
    }
}

fn say(text: &str) -> Message {
    Message::assistant(text)
}

/// What each call saves after a check that saw the whole run and allowed this.
async fn changed(calls: &[&[Message]], seen: &[Message], allowed: &[Message]) -> Vec<Vec<Message>> {
    let gate = SaveGate::new();
    let mut held = gate.hold().unwrap();
    let calls = calls.iter().map(|call| HeldAnswer::call(call.to_vec()));
    let calls: Vec<HeldAnswer> = calls.collect();
    for call in &calls {
        let save = std::future::ready(Ok(()));
        gate.save_answer(call.clone(), save).await.unwrap();
    }
    held.release_changed(seen, allowed.to_vec()).await.unwrap();
    calls.iter().map(HeldAnswer::messages).collect()
}

/// The check sees the results too, and the histories get them from other saves.
#[tokio::test]
async fn a_change_gives_each_call_its_own_messages() {
    let asks = Message::new(Role::ASSISTANT, vec![call("1", "lookup")]);
    let result = Message::new(Role::TOOL, vec![Content::function_result("1", "found")]);
    let calls: [&[Message]; 2] = [std::slice::from_ref(&asks), &[say("private")]];
    // The answer of an agent names its author, and the save of a call does not know it.
    let named = |mut message: Message| {
        message.author_name = Some("desk".to_owned());
        message
    };
    let seen = [asks.clone(), result.clone(), say("private")].map(named);

    let allowed = [asks.clone(), result.clone(), say("clean")];
    let saved = changed(&calls, &seen, &allowed).await;
    assert_eq!(saved, [vec![asks.clone()], vec![say("clean")]]);

    let allowed = [asks.clone(), result.clone(), say("clean"), say("more")];
    let saved = changed(&calls, &seen, &allowed).await;
    assert_eq!(saved, [vec![asks.clone()], allowed[2..].to_vec()]);

    // The call is gone, so no save may have it.
    let saved = changed(&calls, &seen, &[say("clean")]).await;
    assert_eq!(saved, [vec![], vec![say("clean")]]);

    // Nobody knows this text any more. It is never saved as it was.
    let calls: [&[Message]; 1] = [&[say("another form")]];
    let allowed = [asks, result, say("clean")];
    assert_eq!(changed(&calls, &seen, &allowed).await, [[say("clean")]]);
}

/// The same text twice in one run, and the first one is saved already. The change belongs to the last one.
#[tokio::test]
async fn a_change_finds_the_last_one_of_equal_texts() {
    let seen = [say("ok"), Message::user("sure?"), say("ok")];
    let allowed = [say("ok"), Message::user("sure?"), say("yes")];
    let saved = changed(&[&[say("ok")]], &seen, &allowed).await;
    assert_eq!(saved, [[say("yes")]]);
}
