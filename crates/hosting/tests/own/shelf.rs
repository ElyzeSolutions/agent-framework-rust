use std::sync::Arc;
use std::time::Duration;

use agent_framework_hosting::{Shelf, ShelfLimits};
use agent_framework_testkit::ManualClock;

fn shelf(entries: usize, idle: Option<u64>) -> (Shelf<&'static str, u32>, ManualClock) {
    let clock = ManualClock::new();
    let idle = idle.map(Duration::from_secs);
    let limits = ShelfLimits { entries, idle };
    (Shelf::with_clock(limits, Arc::new(clock.clone())), clock)
}

#[test]
fn the_value_that_nobody_used_goes_first() {
    let (shelf, _) = shelf(2, None);
    shelf.put("a", 1);
    shelf.put("b", 2);
    assert_eq!(shelf.get(&"a"), Some(1));
    shelf.put("c", 3);

    assert_eq!(shelf.get(&"b"), None);
    assert_eq!(shelf.get(&"a"), Some(1));
    assert_eq!(shelf.put("a", 4), Some(1));
    assert_eq!(shelf.len(), 2);
    assert_eq!(shelf.remove(&"a"), Some(4));
    assert_eq!(shelf.remove(&"a"), None);
}

#[test]
fn a_value_that_nobody_uses_gets_too_old() {
    let (shelf, clock) = shelf(10, Some(60));
    shelf.put("a", 1);
    shelf.put("b", 2);
    clock.advance(Duration::from_secs(40));
    assert_eq!(shelf.get(&"a"), Some(1));
    clock.advance(Duration::from_secs(40));

    assert_eq!(shelf.get(&"b"), None);
    assert_eq!(shelf.get(&"a"), Some(1));
    assert_eq!(shelf.len(), 1);
}

#[test]
fn a_search_is_no_use() {
    let (shelf, clock) = shelf(10, Some(60));
    shelf.put("a", 1);
    shelf.put("b", 2);
    assert_eq!(shelf.find(|key| *key == "a"), [1]);
    clock.advance(Duration::from_secs(40));
    assert_eq!(shelf.find(|key| *key == "a"), [1]);
    shelf.get(&"b");
    clock.advance(Duration::from_secs(40));

    assert_eq!(shelf.find(|_| true), [2]);
}
