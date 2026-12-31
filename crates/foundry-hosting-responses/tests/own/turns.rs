//! Who can go on with what, after a restart, a failure or a caller that left.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Message};
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_testkit::{Act, text_updates};
use serde_json::json;
use tokio::sync::Semaphore;

use crate::support::approvals::{Guarded, decide};
use crate::support::flows::Flows;
use crate::support::models::kept;
use crate::support::works::{
    ID, TALK, WORK, Work, assert_done, assert_failed, keep_thread, lose, texts,
};
use crate::support::{Caller, Reader, agent, answers, ask, both, host, updates_of};

/// A caller without a name is not the user who has the conversation.
#[tokio::test]
async fn an_unknown_caller_has_a_state_of_its_own() {
    let flows = Flows::counting();
    let known = flows.caller().say(json!({"text": "one"}).to_string()).await;
    let nobody = Caller::local(flows.host());
    let more = json!({"previous_response_id": known.id()});
    let ticket = json!({"text": "two"}).to_string();
    let reply = nobody.say_with(&ticket, false, more).await;
    assert_eq!(reply.answer()["status"], "failed");
    assert_eq!(reply.answer()["output"], json!([]));
}

/// Without `recover_background` a lost answer says that it failed, and the work does not start again.
#[tokio::test(start_paused = true)]
async fn an_answer_without_recovery_fails_after_a_restart() {
    let work = Work::new(Act::decide(|request| {
        keep_thread(request);
        Act::Wait(vec![])
    }));
    let host = || {
        host(&work.agent)
            .history(HistorySource::Agent)
            .sessions(Arc::new(work.sessions.clone()))
            .responses(Arc::clone(&work.store))
    };
    lose(&work, host(), json!({}), |work| work.agent.open_runs() == 1).await;
    let answer = Caller::local(host()).until_done(ID).await;
    assert_failed(&answer, "An internal server error occurred.");
    assert_eq!(work.agent.requests().len(), 1);
    assert_eq!(work.sessions.state(ID, WORK), None);
}

/// The next turn goes on in the same conversation at the service.
#[tokio::test(start_paused = true)]
async fn a_conversation_goes_on_after_work_at_the_service() {
    let work = Work::new(Act::decide(|request| {
        keep_thread(request);
        let texts = texts("done");
        both(updates_of(texts.messages.clone()), texts)
    }));
    assert_done(&work.run(json!({"conversation": TALK})).await);
    let caller = Caller::local(work.host());
    let more = json!({"conversation": TALK, "store": true});
    caller.say_with("next", false, more).await.complete();
    let last = work.agent.requests().pop().unwrap();
    assert_eq!(last.input, vec![Message::user("next")]);
}

/// A caller that leaves an answer in the background does not stop it.
#[tokio::test]
async fn a_background_answer_goes_on_without_its_reader() {
    let gate = Arc::new(Semaphore::new(0));
    let last = Act::Stream(text_updates("m", &["done"]));
    let act = Act::Gate(
        text_updates("m", &["go "]),
        Arc::clone(&gate),
        Box::new(last),
    );
    let agent = agent(act);
    let host = host(&agent).responses(answers());
    let caller = Caller::local(host).with_header("x-agent-response-id", ID);
    let mut body = ask("hi", true);
    body["background"] = json!(true);
    let mut reader = Reader::new(caller.open(&body).await);
    reader.until("response.output_text.delta").await;
    drop(reader);
    gate.add_permits(1);
    assert_eq!(caller.until_done(ID).await["status"], "completed");
}

#[tokio::test]
async fn a_failed_run_does_not_open_the_question_again() {
    let guarded = Guarded::new(&["/safe"]);
    let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("Hello", false).await;
    sessions.fail_save(Some(Error::new(ErrorKind::Storage, "storage unavailable")));
    let yes = decide(&first.question(), true);
    let failed = caller.reply_to(&first, vec![yes.clone()], false).await;
    assert_eq!(failed.answer()["status"], "failed");
    // The host must close the question before the run, and it could not.
    guarded.assert_ran(&[], 1);
    sessions.fail_save(None);
    caller.reply_to(&first, vec![yes], false).await.complete();
    guarded.assert_ran(&["/safe"], 2);
    let used = json!(sessions.saved().len());
    assert!(used.as_u64().unwrap() > 1);
}

/// The same answer to the first response, after it was used one time. This is a fork, and the tool must not run a second time.
#[tokio::test]
async fn an_answer_counts_one_time_also_for_the_first_response() {
    let guarded = Guarded::new(&["/safe"]);
    let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("Hello", false).await;
    let yes = decide(&first.question(), true);
    caller
        .reply_to(&first, vec![yes.clone()], false)
        .await
        .complete();
    let before = json!(sessions.get(&first.id()).unwrap());
    let again = caller.reply_to(&first, vec![yes], false).await;
    assert_eq!(again.answer()["status"], "failed");
    guarded.assert_ran(&["/safe"], 2);
    assert_eq!(json!(sessions.get(&first.id()).unwrap()), before);
}
