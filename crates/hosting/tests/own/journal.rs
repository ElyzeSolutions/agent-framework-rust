use agent_framework_hosting::{Journal, Missed};
use agent_framework_testkit::in_time;

#[tokio::test]
async fn each_reader_starts_where_it_wants_and_waits_for_the_rest() {
    let journal = Journal::new(1000);
    journal.write("a", 1);
    journal.write("b", 1);
    let mut late = journal.read(1);
    let mut whole = journal.read(0);
    let writer = journal.clone();
    let writer = tokio::spawn(async move {
        tokio::task::yield_now().await;
        writer.write("c", 1);
        writer.end();
        writer.write("after the end", 1);
    });

    let mut seen = Vec::new();
    in_time(async {
        while let Ok(Some(event)) = whole.next().await {
            seen.push(event);
        }
    })
    .await;

    assert_eq!(seen, ["a", "b", "c"]);
    assert_eq!(late.next().await, Ok(Some("b")));
    assert_eq!(late.next().await, Ok(Some("c")));
    assert_eq!(late.next().await, Ok(None));
    writer.await.unwrap();
}

#[tokio::test]
async fn a_large_journal_forgets_its_oldest_events() {
    let journal = Journal::new(10);
    let mut slow = journal.read(0);
    for at in 0..1000 {
        journal.write(at, 4);
    }
    journal.end();

    assert_eq!(slow.next().await, Err(Missed));
    assert_eq!(slow.next().await, Ok(Some(998)));
    assert_eq!(slow.next().await, Ok(Some(999)));
    assert_eq!(slow.next().await, Ok(None));
    // A number that nobody wrote yet is the end too.
    assert_eq!(journal.read(u64::MAX).next().await, Ok(None));
}

#[tokio::test]
async fn one_event_can_be_larger_than_the_limit() {
    let journal = Journal::new(10);
    journal.write("large", 100);
    assert_eq!(journal.read(0).next().await, Ok(Some("large")));
}
