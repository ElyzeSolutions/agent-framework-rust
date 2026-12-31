//! A check looks at the output of a run before it goes into the history.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Error, Message, Result};
use agent_framework_core::{ChatContext, Middleware, Session, from_fn, keys};
use agent_framework_engine::{HeldAnswer, SaveGate};
use agent_framework_testkit::{
    FakeClient, TestAgent, answer, describe, recorded_results, saved_history, say,
};

use super::{Strict, call, gives};

async fn held_run(is_streamed: bool, saves_each_call: bool, is_allowed: bool) -> (Session, u32) {
    let client = FakeClient::new([
        answer(vec![call("1", "lookup")]),
        answer(vec![call("2", "lookup")]),
        say("done"),
    ]);
    let lookup = gives("lookup", "found");
    let mut agent =
        TestAgent::with_history(&client, std::slice::from_ref(&lookup)).provider(Strict);
    agent.saves_each_call = saves_each_call;
    let gate = SaveGate::new();
    agent.gate = Some(gate.clone());
    let session = Session::new();
    let mut held = gate.hold().unwrap();
    let played = agent.run(&session, ["go"], is_streamed).await;
    // The later calls see the earlier ones, although no history has them.
    let requests = client.requests();
    let expected = [
        "user:text:go",
        "assistant:function_call:1",
        "tool:function_result:1",
        "assistant:function_call:2",
        "tool:function_result:2",
    ];
    assert_eq!(describe(requests[2].messages.visible()), expected);
    assert_eq!(played.response().text(), "done");
    assert_eq!(saved_history(&session).len(), 0);
    if is_allowed {
        held.release().await.unwrap();
    }
    drop(held);
    (session, lookup.call_count())
}

#[tokio::test]
async fn an_allowed_output_is_saved_once() {
    for (is_streamed, saves_each_call) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let (session, calls) = held_run(is_streamed, saves_each_call, true).await;
        let expected = [
            "user:text:go",
            "assistant:function_call:1",
            "tool:function_result:1",
            "assistant:function_call:2",
            "tool:function_result:2",
            "assistant:text:done",
        ];
        assert_eq!(describe(&saved_history(&session)), expected);
        assert_eq!(calls, 2);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

/// The output is lost, and the results of the tools stay in the record: the tools did their work.
#[tokio::test]
async fn a_refused_output_never_reaches_the_history() {
    for (is_streamed, saves_each_call) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let (session, _) = held_run(is_streamed, saves_each_call, false).await;
        assert_eq!(saved_history(&session).len(), 0);
        assert_eq!(recorded_results(&session).len(), 2);
        let text = serde_json::to_string(&session).unwrap();
        assert!(!text.contains("done"));
    }
}

/// A program puts the next closed gate into the variable of the last one. The old value goes away then, and it must not open the gate.
#[tokio::test]
async fn an_old_value_does_not_open_the_gate() {
    let gate = SaveGate::new();
    let is_saved = Arc::new(AtomicBool::new(false));
    let mut held = gate.hold().unwrap();
    held.release().await.unwrap();
    let old = std::mem::replace(&mut held, gate.hold().unwrap());
    let note = Arc::clone(&is_saved);
    let save = async move {
        note.store(true, Ordering::SeqCst);
        Ok(())
    };
    gate.save(save).await.unwrap();
    drop(old);
    assert!(gate.hold().is_err(), "the gate is still closed");
    assert!(!is_saved.load(Ordering::SeqCst));
    held.release().await.unwrap();
    assert!(is_saved.load(Ordering::SeqCst));
}

/// A save fails. The next check of the same gate does not decide about the saves that are left.
#[tokio::test]
async fn saves_that_are_left_belong_to_their_check() {
    let gate = SaveGate::new();
    let count = Arc::new(AtomicU32::new(0));
    let add = |count: &Arc<AtomicU32>| {
        let count = Arc::clone(count);
        async move {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    };
    let mut held = gate.hold().unwrap();
    let broken = async { Err(Error::other("disk is full")) };
    gate.save(broken).await.unwrap();
    gate.save(add(&count)).await.unwrap();
    assert!(held.release().await.is_err());
    let refused = gate.hold().unwrap();
    gate.save(add(&count)).await.unwrap();
    drop(refused);
    assert_eq!(count.load(Ordering::SeqCst), 0);
    held.release().await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

/// Notes the messages that a save writes.
fn write_down(
    answer: &HeldAnswer,
    saved: &Arc<Mutex<Vec<String>>>,
) -> impl Future<Output = Result<()>> + use<> {
    let (answer, saved) = (answer.clone(), Arc::clone(saved));
    async move {
        let texts = answer.messages();
        let texts = texts.iter().map(Message::text);
        saved.lock().unwrap().extend(texts);
        Ok(())
    }
}

#[tokio::test]
async fn a_changed_answer_is_saved_in_its_new_form() {
    let gate = SaveGate::new();
    let saved = Arc::default();
    let mut held = gate.hold().unwrap();
    let texts = ["first", "second", "third"];
    for text in texts {
        let answer = HeldAnswer::new(vec![Message::assistant(text)]);
        let work = write_down(&answer, &saved);
        gate.save_answer(answer, work).await.unwrap();
    }
    let allowed = vec![Message::assistant("***")];
    // A middleware tried several times and took the second answer.
    let seen = [Message::assistant("second")];
    held.release_changed(&seen, allowed.clone()).await.unwrap();
    assert_eq!(*saved.lock().unwrap(), ["first", "***", "third"]);

    // No save has exactly the answer that the check saw. The last one is not saved as it was.
    let mut held = gate.hold().unwrap();
    for text in ["fourth", "fifth"] {
        let answer = HeldAnswer::new(vec![Message::assistant(text)]);
        let work = write_down(&answer, &saved);
        gate.save_answer(answer, work).await.unwrap();
    }
    let seen = [Message::assistant("another one")];
    held.release_changed(&seen, allowed).await.unwrap();
    assert_eq!(saved.lock().unwrap()[3..], ["fourth", "***"]);
}

/// A loop gives the answers of its rounds as one. The check did not say which round an allowed message belongs to.
#[tokio::test]
async fn a_change_of_a_sum_reaches_the_saves_of_its_runs() {
    let gate = SaveGate::new();
    let saved = Arc::default();
    let say = |texts: &[&str]| texts.iter().copied().map(Message::assistant).collect();
    let rounds: [Vec<Message>; 3] = [say(&["left"]), say(&["secret", "more"]), say(&["end"])];
    let sum: Vec<Message> = rounds[1..].concat();
    let mut held = gate.hold().unwrap();
    let answers = rounds.map(HeldAnswer::new).into_iter();
    for answer in answers.chain([HeldAnswer::sum(sum.clone())]) {
        let work = write_down(&answer, &saved);
        gate.save_answer(answer, work).await.unwrap();
    }
    held.release_changed(&sum, say(&["clean", "end"]))
        .await
        .unwrap();
    // A middleware threw the first answer away, and the check never saw it.
    let texts = ["left", "clean", "end", "clean", "end"];
    assert_eq!(*saved.lock().unwrap(), texts);
}

/// Two tries can give the same answer. The refused text must not stay because of the other one.
#[tokio::test]
async fn a_change_reaches_each_save_of_the_same_answer() {
    let gate = SaveGate::new();
    let saved = Arc::default();
    let mut held = gate.hold().unwrap();
    for _ in 0..2 {
        let answer = HeldAnswer::new(vec![Message::assistant("raw")]);
        let work = write_down(&answer, &saved);
        gate.save_answer(answer, work).await.unwrap();
    }
    let allowed = vec![Message::assistant("clean")];
    let seen = [Message::assistant("raw")];
    held.release_changed(&seen, allowed).await.unwrap();
    assert_eq!(*saved.lock().unwrap(), ["clean", "clean"]);
}

/// One save has the whole answer, and another one a part of it. The refused text must not stay in the part.
#[tokio::test]
async fn a_part_does_not_keep_what_the_whole_answer_lost() {
    let gate = SaveGate::new();
    let mut held = gate.hold().unwrap();
    let seen = vec![Message::assistant("private"), Message::assistant("public")];
    let part = HeldAnswer::new(seen[..1].to_vec());
    let whole = HeldAnswer::new(seen.clone());
    for answer in [&part, &whole] {
        let save = std::future::ready(Ok(()));
        gate.save_answer(answer.clone(), save).await.unwrap();
    }
    held.release_changed(&seen, seen[1..].to_vec())
        .await
        .unwrap();
    assert_eq!(whole.messages(), seen[1..]);
    assert_eq!(part.messages(), []);
}

#[tokio::test]
async fn a_gate_inside_of_another_one_waits_for_both() {
    let outer = SaveGate::new();
    let inner = SaveGate::inside(outer.clone());
    let saved = Arc::default();
    let answer = HeldAnswer::new(vec![Message::assistant("raw")]);
    let work = write_down(&answer, &saved);
    let mut outer_held = outer.hold().unwrap();
    let mut inner_held = inner.hold().unwrap();
    inner.save_answer(answer, work).await.unwrap();
    let seen = [Message::assistant("raw")];
    let allowed = vec![Message::assistant("clean")];
    inner_held.release_changed(&seen, allowed).await.unwrap();
    assert_eq!(
        *saved.lock().unwrap(),
        [""; 0],
        "the outer check has not spoken"
    );
    outer_held.release().await.unwrap();
    assert_eq!(*saved.lock().unwrap(), ["clean"]);
    // An open gate also gives the save to the outer one.
    let outer_held = outer.hold().unwrap();
    let answer = HeldAnswer::new(vec![Message::assistant("later")]);
    let work = write_down(&answer, &saved);
    inner.save_answer(answer, work).await.unwrap();
    drop(outer_held);
    assert_eq!(*saved.lock().unwrap(), ["clean"]);
}

#[test]
fn a_held_answer_shows_no_text() {
    let answer = HeldAnswer::new(vec![Message::assistant("secret")]);
    let shown = format!("{answer:?}");
    assert!(!shown.contains("secret"), "{shown}");
}

/// What the check of one model call does: it holds the save of this call, and then changes, refuses or allows the answer.
fn check_each_call(
    verdict: fn(&ChatResponse) -> Option<&'static str>,
) -> impl Middleware<ChatContext> {
    from_fn(move |context: &mut ChatContext, next| {
        Box::pin(async move {
            let gate = SaveGate::new();
            let mut held = gate.hold()?;
            context.metadata.typed_mut().insert(gate);
            next.run(context).await?;
            context.metadata.typed_mut().remove::<SaveGate>();
            let change = move |answer: ChatResponse| async move {
                let seen = answer.messages.clone();
                match verdict(&answer) {
                    None => {
                        held.release().await?;
                        Ok(None)
                    }
                    Some("") => Err(Error::other("refused")),
                    Some(text) => {
                        let messages = vec![Message::assistant(text)];
                        held.release_changed(&seen, messages.clone()).await?;
                        Ok(Some(ChatResponse { messages, ..answer }))
                    }
                }
            };
            context.change_reply(|reply| reply.hold_and_change(change, ChatResponse::to_updates));
            Ok(())
        })
    })
}

/// The gate of a model call goes before the gate of the run: its save does not wait for the end of the run.
#[tokio::test]
async fn the_gate_of_a_model_call_decides_about_its_save() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([answer(vec![call("1", "lookup")]), say("raw")]);
        let verdict = |answer: &ChatResponse| (answer.text() == "raw").then_some("clean");
        let mut agent = TestAgent::with_history(&client, &[gives("lookup", "found")]);
        agent = agent.each_call().chat(check_each_call(verdict));
        let gate = SaveGate::new();
        agent.gate = Some(gate.clone());
        let session = Session::new();
        let held = gate.hold().unwrap();
        let played = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(played.response().text(), "clean");
        drop(held);
        let expected = [
            "user:text:go",
            "assistant:function_call:1",
            "tool:function_result:1",
            "assistant:text:clean",
        ];
        assert_eq!(describe(&saved_history(&session)), expected);
    }
}

/// An outer middleware asks again after a refused answer. The model never reads what was refused.
#[tokio::test]
async fn a_refused_answer_does_not_wait_for_the_next_try() {
    let client = FakeClient::new([answer(vec![call("1", "lookup")]), say("bad"), say("good")]);
    let again = from_fn(|context: &mut ChatContext, next| {
        Box::pin(async move {
            let request = context.request.clone();
            next.run(context).await?;
            if context.response().await.is_err() {
                context.request = request;
                next.run(context).await?;
            }
            Ok(())
        })
    });
    let verdict = |answer: &ChatResponse| (answer.text() == "bad").then_some("");
    let agent = TestAgent::with_history(&client, &[gives("lookup", "found")]);
    let agent = agent.each_call().chat(again).chat(check_each_call(verdict));
    let session = Session::new();
    let played = agent.run(&session, ["go"], false).await;
    assert_eq!(played.response().text(), "good");
    let sent = describe(client.requests()[2].messages.visible());
    assert!(!sent.contains(&"assistant:text:bad".to_owned()), "{sent:?}");
    let saved = describe(&saved_history(&session));
    assert_eq!(saved.last().unwrap(), "assistant:text:good");
    assert!(!saved.contains(&"assistant:text:bad".to_owned()));
}
