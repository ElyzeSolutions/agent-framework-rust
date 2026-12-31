//! What each store of live text must do.

use agent_framework_core::types::{AgentResponseUpdate, ErrorKind};

use super::*;

fn text(text: &str) -> LiveKind {
    let mut update = AgentResponseUpdate::default();
    update.contents.push(Content::text(text));
    LiveKind::Update(Box::new(update))
}

fn words(page: &LivePage) -> Vec<String> {
    page.iter().map(|(_, event)| word(&event.kind)).collect()
}

/// Give a store with this name of your own to these rules.
async fn check(live: &dyn LiveChannel) {
    let turn = TurnKey::new("@dafx-a@1", "turn/ü\n1");
    let other = TurnKey::new("@dafx-a@1", "turn");
    assert_eq!(live.read(&turn, None).await.unwrap().len(), 0);
    let event = |kind| LiveEvent::new("run", kind);
    let first = vec![event(LiveKind::Started), event(text("a"))];
    live.push(&turn, first).await.unwrap();
    live.push(&other, vec![event(text("other"))]).await.unwrap();
    live.push(&turn, vec![event(text("b"))]).await.unwrap();

    // Each reader begins where it wants, and a cursor stays good.
    let all = live.read(&turn, None).await.unwrap();
    assert_eq!(words(&all), ["<start>", "a", "b"]);
    assert!(all.iter().all(|(_, event)| event.run == "run"));
    for (number, (cursor, _)) in all.iter().enumerate() {
        let rest = live.read(&turn, Some(cursor)).await.unwrap();
        assert_eq!(words(&rest), words(&all)[number + 1..]);
    }

    // A reader at the end gets the next event, also when it comes while the reader waits.
    let last = &all[2].0;
    let late = async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        live.push(&turn, vec![event(LiveKind::Ended)]).await
    };
    let read = async {
        loop {
            let page = live.read(&turn, Some(last)).await.unwrap();
            if !page.is_empty() {
                return page;
            }
        }
    };
    let (page, pushed) = in_time(async { tokio::join!(read, late) }).await;
    pushed.unwrap();
    assert_eq!(words(&page), ["<end>"]);
    let bad = live.read(&turn, Some("private")).await.unwrap_err();
    assert_eq!(bad.kind(), ErrorKind::InvalidValue);
    assert!(!bad.message().contains("private"));

    // The stop is for one turn, and it can come before the turn and two times.
    let next = TurnKey::new("@dafx-a@1", "turn-2");
    assert!(!live.is_stopped(&next).await.unwrap());
    live.stop(&next).await.unwrap();
    live.stop(&next).await.unwrap();
    assert!(live.is_stopped(&next).await.unwrap());
    assert!(!live.is_stopped(&turn).await.unwrap());
    assert_eq!(live.read(&next, None).await.unwrap().len(), 0);
}

#[tokio::test]
async fn the_store_in_memory_keeps_the_rules() {
    check(&MemoryLive::new()).await;
}

/// A turn without a reader must not fill the memory, and a reader that comes too late must know that something is gone.
#[tokio::test]
async fn the_store_in_memory_has_a_limit() {
    let live = MemoryLive::new().with_limit(3);
    let turn = TurnKey::new("a", "1");
    for name in ["a", "b", "c", "d", "e"] {
        let event = LiveEvent::new("run", text(name));
        live.push(&turn, vec![event]).await.unwrap();
    }
    let all = live.read(&turn, None).await.unwrap();
    assert_eq!(words(&all), ["<missing>", "c", "d", "e"]);
    let rest = live.read(&turn, Some(&all[0].0)).await.unwrap();
    assert_eq!(words(&rest), ["c", "d", "e"]);
}

/// The events are for a store of the program, so they can be JSON. The text of the conversation is not in `Debug`.
#[test]
fn an_event_as_json_and_as_debug_text() {
    for kind in [
        LiveKind::Started,
        text("private"),
        LiveKind::Missing,
        LiveKind::Ended,
    ] {
        let event = LiveEvent::new("run", kind);
        let json = serde_json::to_string(&event).unwrap();
        let back: LiveEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
        assert_eq!(word(&back.kind), word(&event.kind));
        assert!(!format!("{event:?}").contains("private"));
    }
}
