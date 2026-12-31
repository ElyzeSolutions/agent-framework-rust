//! Lost answers, lost races, and the limits of the service.

use std::time::Duration;

use agent_framework_core::types::{Content, ErrorKind, FunctionCall, FunctionResult, Message};
use agent_framework_core::{HistoryStore, Session};
use agent_framework_cosmos::CosmosHistory;

use crate::support::{Fake, Seen, Trouble};

fn store(fake: &Fake) -> CosmosHistory {
    let builder = CosmosHistory::builder().source_id("mem");
    builder.in_container(fake.history_table()).build().unwrap()
}

/// Another process: it has the same container and its own client.
fn second(fake: &Fake) -> CosmosHistory {
    let container = fake.client().container("db1", "history").unwrap();
    let builder = CosmosHistory::builder().source_id("mem");
    builder.in_container(container).build().unwrap()
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

async fn stored(fake: &Fake) -> Vec<String> {
    texts(&second(fake).load(&Session::with_id("s1")).await.unwrap())
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_stores_a_message_one_time() {
    for trouble in [
        Trouble::LostAnswer,
        Trouble::LostRequest,
        Trouble::Status(503, vec![]),
    ] {
        let fake = Fake::new();
        let store = store(&fake);
        fake.trouble(Seen::is_batch, trouble);

        // One message of a person without an id: no comparison of messages can find it again.
        store
            .save(&Session::with_id("s1"), &["yes".into()])
            .await
            .unwrap();

        assert_eq!(stored(&fake).await, ["yes"]);
    }
}

#[tokio::test(start_paused = true)]
async fn many_lost_answers_in_a_long_save_do_no_harm() {
    let fake = Fake::new();
    let store = store(&fake);
    let messages: Vec<Message> = (0..250)
        .map(|index| format!("m{}", index % 3).into())
        .collect();
    for trouble in [
        Trouble::LostAnswer,
        Trouble::LostRequest,
        Trouble::LostAnswer,
    ] {
        fake.trouble(Seen::is_batch, trouble);
    }
    store
        .save(&Session::with_id("s1"), &messages)
        .await
        .unwrap();
    assert_eq!(stored(&fake).await, texts(&messages));
}

#[tokio::test(start_paused = true)]
async fn a_save_that_ended_without_an_answer_goes_on_in_the_next_save() {
    for is_stored in [true, false] {
        let fake = Fake::new();
        let first = store(&fake);
        let session = Session::with_id("s1");
        let trouble = if is_stored {
            Trouble::LostAnswer
        } else {
            Trouble::LostRequest
        };
        fake.trouble(Seen::is_batch, trouble);
        // The first query of a save works, the ones after the lost answer do not.
        let is_look = |seen: &Seen| seen.is_query() && seen.query().contains("c.id = @id");
        fake.trouble(is_look, Trouble::Status(403, vec![]));
        let error = first.save(&session, &["yes".into()]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);

        // The program saves the session and goes on in another process.
        let session: Session =
            serde_json::from_value(serde_json::to_value(&session).unwrap()).unwrap();
        second(&fake).save(&session, &["yes".into()]).await.unwrap();
        assert_eq!(stored(&fake).await, ["yes"], "stored: {is_stored}");

        // Later the same text is a new message.
        second(&fake).save(&session, &["yes".into()]).await.unwrap();
        assert_eq!(stored(&fake).await, ["yes", "yes"]);
        assert!(session.state().unwrap().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn two_writers_do_not_mix_or_lose_messages() {
    for old in [vec![], vec![Message::user("q"), Message::assistant("a")]] {
        let fake = Fake::new();
        let store = store(&fake);
        let session = Session::with_id("s1");
        store.save(&session, &old).await.unwrap();
        let other = Trouble::Before(Box::new(|fake| {
            let fake = fake.clone();
            let work = async move {
                let messages = ["other 1".into(), "other 2".into()];
                second(&fake)
                    .save(&Session::with_id("s1"), &messages)
                    .await
                    .unwrap();
            };
            // The fake is not asynchronous, so the other writer has a thread and a runtime of its own.
            std::thread::spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build();
                runtime.unwrap().block_on(work);
            })
            .join()
            .unwrap();
        }));
        fake.trouble(Seen::is_batch, other);

        store
            .save(&session, &["mine 1".into(), "mine 2".into()])
            .await
            .unwrap();

        let mut expected = texts(&old);
        expected.extend(["other 1", "other 2", "mine 1", "mine 2"].map(String::from));
        assert_eq!(stored(&fake).await, expected);
    }
}

#[tokio::test]
async fn the_etag_finds_a_conversation_that_somebody_cleared() {
    let fake = Fake::new();
    let store = store(&fake);
    let session = Session::with_id("s1");
    let mut messages = vec![Message::user("A"), Message::assistant("B")];
    store.save(&session, &messages).await.unwrap();
    messages.push(Message::user("C"));
    fake.trouble(
        Seen::is_batch,
        Trouble::Before(Box::new(|fake| fake.remove("history", |_| true))),
    );

    store.save(&session, &messages).await.unwrap();

    // The third message must not stand alone.
    let batches = fake.batches();
    assert_eq!(batches[1].operations("Read").len(), 1);
    assert!(batches[1].body[0]["ifMatch"].is_string());
    assert_eq!(stored(&fake).await, ["A", "B", "C"]);
}

/// The documentation of the service names the condition only for writes. So the ids alone must be enough.
#[tokio::test]
async fn a_conversation_that_somebody_replaced_is_found() {
    for is_strict in [true, false] {
        let session = Session::with_id("s1");
        let other = Fake::new();
        let others = [Message::user("X"), Message::assistant("Y")];
        store(&other).save(&session, &others).await.unwrap();
        let others = other.documents("history");

        let fake = Fake::new();
        if !is_strict {
            fake.ignore_conditions_of_reads();
        }
        let store = store(&fake);
        let mut messages = vec![Message::user("A"), Message::assistant("B")];
        store.save(&session, &messages).await.unwrap();
        messages.push(Message::user("C"));
        let replace = move |fake: &Fake| {
            fake.remove("history", |_| true);
            for document in others {
                fake.put("history", document);
            }
        };
        fake.trouble(Seen::is_batch, Trouble::Before(Box::new(replace)));

        store.save(&session, &messages).await.unwrap();

        assert_eq!(fake.batches().len(), 3);
        assert_eq!(stored(&fake).await, ["X", "Y", "A", "B", "C"]);
    }
}

#[tokio::test(start_paused = true)]
async fn eight_writers_at_once_keep_all_messages_in_blocks() {
    let fake = Fake::new();
    store(&fake);
    let mut tasks = tokio::task::JoinSet::new();
    for writer in 0..8 {
        let store = second(&fake);
        tasks.spawn(async move {
            let messages = [format!("{writer}-a").into(), format!("{writer}-b").into()];
            store
                .save(&Session::with_id("s1"), &messages)
                .await
                .unwrap();
        });
    }
    tasks.join_all().await;
    let stored = stored(&fake).await;
    assert_eq!(stored.len(), 16);
    for pair in stored.chunks(2) {
        assert_eq!(pair[0].replace("-a", "-b"), pair[1]);
    }
}

#[tokio::test]
async fn large_messages_go_in_several_batches() {
    let fake = Fake::new();
    let store = store(&fake);
    let messages: Vec<Message> = (0..5)
        .map(|index| format!("{index}{}", "é".repeat(400_000)).into())
        .collect();
    store
        .save(&Session::with_id("s1"), &messages)
        .await
        .unwrap();
    assert_eq!(fake.batches().len(), 3);
    assert_eq!(stored(&fake).await, texts(&messages));
}

#[tokio::test]
async fn a_batch_that_the_service_finds_too_large_is_cut_in_halves() {
    let fake = Fake::new();
    let store = store(&fake);
    fake.trouble(Seen::is_batch, Trouble::Status(413, vec![]));
    let messages: Vec<Message> = (0..4).map(|index| format!("m{index}").into()).collect();
    store
        .save(&Session::with_id("s1"), &messages)
        .await
        .unwrap();
    assert_eq!(stored(&fake).await, texts(&messages));
    assert_eq!(fake.batches()[1].operations("Create").len(), 2);
}

#[tokio::test]
async fn a_message_that_can_never_be_stored_is_a_clear_error_before_any_write() {
    let fake = Fake::new();
    let store = store(&fake);
    let messages = ["small".into(), "x".repeat(2_200_000).into()];
    let error = store
        .save(&Session::with_id("s1"), &messages)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("Message 1 (user)"), "{error}");
    assert!(fake.batches().is_empty());
}

#[tokio::test(start_paused = true)]
async fn waits_when_the_service_is_busy() {
    let fake = Fake::new();
    let store = store(&fake);
    let busy = || Trouble::Status(429, vec![("x-ms-retry-after-ms", "1500")]);
    fake.trouble(Seen::is_batch, busy());
    fake.trouble(Seen::is_batch, busy());
    let start = tokio::time::Instant::now();
    store
        .save(&Session::with_id("s1"), &["a".into()])
        .await
        .unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(3));
    assert_eq!(stored(&fake).await, ["a"]);
}

#[tokio::test]
async fn an_error_of_the_service_reaches_the_program() {
    let fake = Fake::new();
    let store = store(&fake);
    fake.delete_table("history");
    let session = Session::with_id("s1");
    for error in [
        store.load(&session).await.unwrap_err(),
        store.save(&session, &["a".into()]).await.unwrap_err(),
        store.clear(&session).await.unwrap_err(),
    ] {
        let cause: &agent_framework_cosmos::CosmosError = error.downcast_ref().unwrap();
        assert_eq!(cause.status(), Some(404));
    }
}

#[tokio::test(start_paused = true)]
async fn a_clear_ends_when_somebody_else_clears_too() {
    let fake = Fake::new();
    let store = store(&fake);
    let session = Session::with_id("s1");
    store
        .save(&session, &["a".into(), "b".into(), "c".into()])
        .await
        .unwrap();
    let is_first = |document: &serde_json::Value| document["message"]["contents"][0]["text"] == "a";
    fake.trouble(
        Seen::is_batch,
        Trouble::Before(Box::new(move |fake| fake.remove("history", is_first))),
    );
    fake.trouble(Seen::is_batch, Trouble::LostAnswer);
    assert_eq!(store.clear(&session).await.unwrap(), 3);
    assert_eq!(store.count(&session).await.unwrap(), 0);
}

#[tokio::test]
async fn the_newest_messages_never_start_with_a_result_without_its_call() {
    let fake = Fake::new();
    store(&fake);
    let builder = CosmosHistory::builder().source_id("mem").max_messages(2);
    let container = fake.client().container("db1", "history").unwrap();
    let store = builder.in_container(container).build().unwrap();
    let session = Session::with_id("s1");
    let call = FunctionCall::new("c1", "look", "{}");
    let messages = [
        Message::user("q"),
        Message::new(
            agent_framework_core::types::Role::ASSISTANT,
            vec![Content::from(call)],
        ),
        Message::tool(vec![Content::from(FunctionResult::new(
            "c1",
            vec!["found".into()],
        ))]),
        Message::assistant("a"),
    ];
    store.save(&session, &messages).await.unwrap();
    assert_eq!(store.load(&session).await.unwrap(), messages[3..]);
    // A replay of everything is still known, also when the store loads only a part.
    store.save(&session, &messages).await.unwrap();
    assert_eq!(store.count(&session).await.unwrap(), 4);
}

#[tokio::test(start_paused = true)]
#[ignore = "finding 1"]
async fn changed_tail_after_lost_ack_is_not_discarded() {
    let fake = Fake::new();
    let session = Session::with_id("s1");
    fake.trouble(Seen::is_batch, Trouble::LostAnswer);
    fake.trouble(
        |seen| seen.is_query() && seen.query().contains("c.id = @id"),
        Trouble::Status(403, vec![]),
    );
    let first = [Message::user("status"), Message::assistant("pending")];
    store(&fake).save(&session, &first).await.unwrap_err();
    assert_eq!(stored(&fake).await, ["status", "pending"]);

    let next = [Message::user("status"), Message::assistant("complete")];
    second(&fake).save(&session, &next).await.unwrap();
    assert_eq!(stored(&fake).await.last().unwrap(), "complete");
}
