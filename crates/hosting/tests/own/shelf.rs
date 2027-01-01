use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use agent_framework_hosting::{Owner, Shelf, ShelfLimits};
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

/// The value is gone for each reader already. So whoever removes it must not hear that it was here.
#[test]
fn a_value_that_is_too_old_cannot_be_removed() {
    let (shelf, clock) = shelf(10, Some(60));
    shelf.put("a", 1);
    shelf.put("b", 2);
    clock.advance(Duration::from_secs(40));
    shelf.get(&"b");
    clock.advance(Duration::from_secs(40));

    assert_eq!(shelf.remove(&"a"), None);
    assert_eq!(shelf.remove(&"b"), Some(2));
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

/// A shelf whose keys are a person and a number.
fn shared(entries: usize) -> Shelf<(&'static str, u32), bool> {
    let limits = ShelfLimits {
        entries,
        idle: None,
    };
    let shelf = Shelf::new(limits).shared_by(|(name, _): &(&str, u32)| Owner::new(*name).ok());
    shelf.keeping(|is_running| *is_running)
}

fn numbers(shelf: &Shelf<(&'static str, u32), bool>, name: &'static str) -> Vec<u32> {
    let is_here = |number: &u32| !shelf.find(|key| *key == (name, *number)).is_empty();
    (0..20).filter(is_here).collect()
}

#[test]
fn a_busy_owner_pushes_out_its_own_values() {
    let shelf = shared(5);
    shelf.put(("ben", 0), false);
    shelf.put(("ben", 1), false);
    for number in 0..10 {
        shelf.put(("ana", number), false);
        shelf.get(&("ana", 0));
    }

    assert_eq!(numbers(&shelf, "ben"), [0, 1]);
    assert_eq!(numbers(&shelf, "ana"), [0, 8, 9]);
    // Who comes later gets room from the one who has the most.
    shelf.put(("eva", 0), false);
    assert_eq!(numbers(&shelf, "ana"), [0, 9]);
    assert_eq!(numbers(&shelf, "ben"), [0, 1]);
    assert_eq!(shelf.len(), 5);
}

#[test]
fn one_owner_alone_has_the_whole_shelf() {
    let shelf = shared(5);
    for number in 0..10 {
        shelf.put(("ana", number), false);
    }
    assert_eq!(numbers(&shelf, "ana"), [5, 6, 7, 8, 9]);
}

#[test]
fn a_new_owner_gets_a_place_among_many() {
    let shelf = shared(3);
    for name in ["ana", "ben", "eva", "leo"] {
        shelf.put((name, 0), false);
    }
    let here = ["ana", "ben", "eva", "leo"].map(|name| numbers(&shelf, name).len());
    assert_eq!(here, [0, 1, 1, 1]);
}

#[test]
fn a_running_value_goes_for_nobody() {
    let shelf = shared(3);
    shelf.put(("ana", 0), true);
    shelf.put(("ana", 1), false);
    shelf.put(("ben", 0), false);
    for number in 2..5 {
        shelf.put(("ana", number), true);
    }
    // Only running values of ana are left, and ben has fewer than she has.
    assert_eq!(numbers(&shelf, "ana"), [0, 2, 3, 4]);
    assert_eq!(numbers(&shelf, "ben"), [0]);

    shelf.put(("ana", 0), false);
    shelf.put(("ana", 2), false);
    assert_eq!(numbers(&shelf, "ana"), [2, 3, 4]);
    assert_eq!(numbers(&shelf, "ben"), [0]);
}

#[test]
fn a_value_gets_too_old_for_each_owner() {
    let clock = ManualClock::new();
    let limits = ShelfLimits {
        entries: 2,
        idle: Some(Duration::from_secs(60)),
    };
    let shelf = Shelf::with_clock(limits, Arc::new(clock.clone()));
    let shelf = shelf.shared_by(|name: &&str| Owner::new(*name).ok());
    let shelf = shelf.keeping(|is_running| *is_running);
    shelf.put("ana", true);
    clock.advance(Duration::from_secs(70));
    shelf.put("ben", false);
    shelf.put("eva", false);
    assert_eq!(shelf.len(), 2);
    assert_eq!(shelf.get(&"ana"), None);
    assert_eq!(shelf.remove(&"ben"), Some(false));
    assert_eq!(shelf.remove(&"eva"), Some(false));
    assert!(shelf.is_empty());
}

/// The weight of a value is its number, and an even one still runs.
fn heavy(most: usize) -> Shelf<(&'static str, u32), usize> {
    let limits = ShelfLimits {
        entries: 100,
        idle: None,
    };
    let shelf = Shelf::new(limits).shared_by(|(name, _): &(&str, u32)| Owner::new(*name).ok());
    shelf
        .keeping(|weight| weight % 2 == 0)
        .weighing(most, |weight| *weight)
}

fn weights(shelf: &Shelf<(&'static str, u32), usize>, name: &str) -> Vec<usize> {
    let mut found = shelf.find(|key| key.0 == name);
    found.sort_unstable();
    found
}

#[test]
fn the_heaviest_owner_makes_room() {
    let shelf = heavy(100);
    // Many light values are no reason to lose one.
    for number in 0..10 {
        shelf.put(("ben", number), 1);
    }
    shelf.put(("ana", 0), 31);
    shelf.put(("ana", 1), 33);
    shelf.get(&("ana", 0));
    shelf.put(("ana", 2), 35);

    assert_eq!(weights(&shelf, "ana"), [31, 35]);
    assert_eq!(weights(&shelf, "ben").len(), 10);
    // A value with the same key gives its weight back.
    for _ in 0..10 {
        shelf.put(("ana", 0), 51);
    }
    assert_eq!(weights(&shelf, "ana"), [35, 51]);
    shelf.remove(&("ana", 2));
    shelf.put(("eva", 0), 39);
    assert_eq!(weights(&shelf, "ana"), [51]);
    assert_eq!(shelf.len(), 12);
}

#[test]
fn a_running_value_is_never_too_heavy() {
    let shelf = heavy(100);
    shelf.put(("ben", 0), 11);
    shelf.put(("ben", 1), 0);
    shelf.put(("ana", 0), 60);
    shelf.put(("ana", 1), 60);

    // Nothing of ana can go, so ben loses what has a weight. Then the shelf is too heavy until a run ends.
    assert_eq!(weights(&shelf, "ana"), [60, 60]);
    assert_eq!(weights(&shelf, "ben"), [0]);
    shelf.put(("ana", 1), 61);
    assert_eq!(weights(&shelf, "ana"), [60, 61]);
    shelf.put(("eva", 0), 1);
    assert_eq!(weights(&shelf, "ana"), [60]);
    assert_eq!(weights(&shelf, "eva"), [1]);
}

#[test]
fn a_value_that_grows_here_is_weighed_again() {
    let limits = ShelfLimits {
        entries: 100,
        idle: None,
    };
    let shelf = Shelf::new(limits).weighing(100, |one: &Arc<AtomicUsize>| one.load(Relaxed));
    let first = Arc::new(AtomicUsize::new(10));
    shelf.put("first", Arc::clone(&first));
    shelf.put("second", Arc::new(AtomicUsize::new(10)));
    shelf.weigh_again(&"nobody");
    first.store(90, Relaxed);
    shelf.weigh_again(&"first");
    assert_eq!(shelf.len(), 2);

    // It was not used since the other one came, but it is the one that grew.
    first.store(91, Relaxed);
    shelf.weigh_again(&"first");
    assert!(shelf.get(&"second").is_none());
    assert!(shelf.get(&"first").is_some());

    first.store(1, Relaxed);
    shelf.weigh_again(&"first");
    shelf.put("third", Arc::new(AtomicUsize::new(99)));
    assert_eq!(shelf.len(), 2);
}
