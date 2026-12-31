//! The cases of `pace.json`, with a clock of their own.

use std::time::{Duration, Instant};

use agent_framework_blocks::{Cutter, End, Kind, Op, Pace, Timing};

use crate::random::Random;
use crate::support::{cases, collect, end, rules, str, text, whole};

/// A pace, and a clock that goes to each deadline.
struct Clock {
    start: Instant,
    pace: Pace,
    shows: Vec<(u64, String)>,
    ops: Vec<Op>,
}

impl Clock {
    fn new() -> Self {
        let pace = Pace::new(Cutter::new(rules()), Timing::default());
        Self {
            start: Instant::now(),
            pace,
            shows: Vec::new(),
            ops: Vec::new(),
        }
    }

    fn at(&self, ms: u64) -> Instant {
        self.start + Duration::from_millis(ms)
    }

    fn deadline(&self) -> Option<u64> {
        let at = self.pace.deadline()?;
        Some(u64::try_from((at - self.start).as_millis()).expect("a short time"))
    }

    fn show(&mut self, ms: u64, ops: Vec<Op>) {
        let text = text(&ops);
        if !text.is_empty() {
            self.shows.push((ms, text));
        }
        self.ops.extend(ops);
    }

    /// Goes to a time, and wakes the pace at each deadline before it.
    fn go(&mut self, ms: u64) {
        let mut last = None;
        while let Some(at) = self.deadline().filter(|at| *at < ms) {
            assert!(
                last.is_none_or(|last| at > last),
                "a deadline must bring something forward"
            );
            last = Some(at);
            let ops = self.pace.wake(self.at(at));
            self.show(at, ops);
        }
    }

    fn push(&mut self, ms: u64, text: &str) {
        self.go(ms);
        let ops = self.pace.push(text, self.at(ms));
        self.show(ms, ops);
    }

    fn finish(&mut self, ms: u64, last: End) {
        self.go(ms);
        let ops = self.pace.finish(last);
        self.show(ms, ops);
    }
}

#[test]
fn each_case_shows_the_text_at_its_time() {
    for case in cases(include_str!("pace.json")) {
        let name = str(&case["name"]);
        let mut clock = Clock::new();
        for step in case["in"].as_array().expect("steps") {
            let ms = step[0].as_u64().expect("a time");
            match str(&step[1]) {
                "push" => clock.push(ms, str(&step[2])),
                _ => clock.finish(ms, end(str(&step[2]))),
            }
        }
        let shows: Vec<(u64, String)> =
            serde_json::from_value(case["shows"].clone()).expect("shows");
        assert_eq!(clock.shows, shows, "{name}");
    }
}

#[test]
fn late_text_gives_no_deadline() {
    let mut clock = Clock::new();
    clock.push(0, "[the page](https://exa");
    assert_eq!(clock.deadline(), Some(700));
    clock.go(701);
    assert_eq!(clock.deadline(), None);
    assert_eq!(clock.shows, []);
    clock.push(5_000, "mple.com");
    assert_eq!(clock.deadline(), None);
    clock.push(6_000, ") is ");
    assert_eq!(
        clock.shows,
        [(6_000, "[the page](https://example.com) is ".to_owned())]
    );
    assert_eq!(clock.deadline(), None);
}

#[test]
fn a_pause_gives_text_one_time() {
    let mut clock = Clock::new();
    clock.push(0, "One is done. Two is");
    clock.go(10_000);
    // The first text at 700, the pause at 800, and then there is no safe place.
    assert_eq!(
        clock.shows,
        [(700, "One is done. ".to_owned()), (800, "Two ".to_owned())]
    );
    assert_eq!(clock.deadline(), None);
}

#[test]
fn the_start_of_a_card_does_not_wait_for_the_gap() {
    let mut clock = Clock::new();
    clock.push(0, "A\n\n");
    clock.push(20, "B\n\n# Title\n\n```card\n{");
    // The text before the card goes out with it, so the order stays.
    assert_eq!(clock.shows[1], (20, "\nB\n\n# Title\n".to_owned()));
    assert!(matches!(
        clock.ops.last(),
        Some(Op::Open {
            kind: Kind::Whole,
            ..
        })
    ));
    // The card itself waits for the gap.
    clock.push(30, "}\n```\n");
    clock.go(1_000);
    assert_eq!(clock.shows[2], (120, "\n```card\n{}\n```\n".to_owned()));
}

#[test]
fn blank_lines_give_no_deadline() {
    let mut clock = Clock::new();
    clock.push(0, " \n\n");
    assert_eq!(clock.deadline(), None);
    clock.push(100, "A\n\n\n");
    assert_eq!(clock.deadline(), None);
}

#[test]
fn a_late_caller_loses_nothing() {
    let mut clock = Clock::new();
    let now = clock.at(0);
    assert_eq!(clock.pace.push("One two thr", now), []);
    // Nobody called `wake`. The next text makes up for it.
    let now = clock.at(2_000);
    let ops = clock.pace.push("ee fo", now);
    assert_eq!(text(&ops), "One two three ");
}

#[test]
fn a_title_that_waited_too_long_goes_out_when_it_is_complete() {
    let mut clock = Clock::new();
    clock.push(0, "# A long ti");
    clock.go(3_000);
    clock.push(3_000, "tle\n");
    assert_eq!(clock.shows, [(3_000, "# A long title\n".to_owned())]);
}

#[test]
fn the_state_can_go_to_another_process() {
    let mut clock = Clock::new();
    clock.push(0, "A\n\n");
    clock.push(10, "B\n\nhalf");
    let (cutter, ready) = clock.pace.into_parts();
    assert_eq!(text(&ready), "\nB\n");
    let mut pace = Pace::new(cutter, Timing::default());
    assert_eq!(text(&pace.finish(End::Interrupted)), "\nhalf");
}

#[test]
fn the_time_does_not_change_the_blocks() {
    for seed in 0..20_000 {
        let mut random = Random::new(seed);
        let input = random.wild();
        let mut clock = Clock::new();
        let mut ms = 0;
        for part in random.cut(&input) {
            ms += [0, 5, 60, 900][random.below(4)];
            clock.push(ms, part);
        }
        clock.go(ms + 10_000);
        assert_eq!(clock.deadline(), None, "nothing waits for ever: {input:?}");
        clock.finish(ms + 10_000, End::Complete);
        // Two releases have the gap between them. Only the end, and the start of a card, do not wait.
        let last = clock.shows.len().saturating_sub(1);
        if !input.contains("card") {
            for pair in clock.shows[..last].windows(2) {
                assert!(pair[1].0 >= pair[0].0 + 100, "{:?}", clock.shows);
            }
        }
        assert_eq!(
            collect(clock.ops),
            whole(&input, End::Complete),
            "{input:?}"
        );
    }
}

/// A time that no clock can show never comes. Only the end gives such a text.
#[test]
fn a_very_long_time_is_no_deadline() {
    let start = Instant::now();
    let later = start + Duration::from_hours(24);
    let mut timing = Timing::default();
    (timing.pause, timing.longest, timing.first) = (Duration::MAX, Duration::MAX, Duration::MAX);
    let mut pace = Pace::new(Cutter::new(rules()), timing);
    assert_eq!(pace.push("half", start), []);
    assert_eq!(pace.deadline(), None);
    assert_eq!(pace.wake(later), []);
    assert_eq!(text(&pace.finish(End::Interrupted)), "half");

    let mut timing = Timing::default();
    timing.gap = Duration::MAX;
    let mut pace = Pace::new(Cutter::new(rules()), timing);
    assert_ne!(pace.push("A\n\n", start), []);
    assert_eq!(pace.push("B\n\nhalf", start), []);
    assert_eq!(pace.deadline(), None);
    assert_eq!(pace.wake(later), []);
    assert_eq!(text(&pace.finish(End::Interrupted)), "\nB\n\nhalf");
}
