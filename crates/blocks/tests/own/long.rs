//! Long texts take linear time.
//!
//! Each limit is far above what linear work needs, also without optimization on a busy machine. Work that grows with
//! the length of the answer would need hours for these texts.

use std::time::{Duration, Instant};

use agent_framework_blocks::{Answer, Cutter, End, Pace, Since, Timing};

use crate::support::{rules, whole};

const LONG: usize = 4 << 20;
/// For one character in each push.
const LESS: usize = 1 << 20;
const LIMIT: Duration = Duration::from_secs(60);

fn check(name: &str, work: impl FnOnce()) {
    let start = Instant::now();
    work();
    let time = start.elapsed();
    assert!(time < LIMIT, "{name}: {time:?}");
}

fn repeat(piece: &str, length: usize) -> String {
    piece.repeat(length / piece.len())
}

/// Texts of several megabytes. Each one is hard for another part of the cutter.
fn texts(length: usize) -> Vec<(&'static str, String)> {
    let repeat = |piece: &str| repeat(piece, length);
    let one_line = |start: &str, piece: &str| format!("{start}{}", repeat(piece));
    vec![
        (
            "a usual answer",
            repeat(
                "## Title\n\nSome text. More text.\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```ts\na();\n```\n\n",
            ),
        ),
        ("one line", repeat("word ")),
        ("one line without a space", repeat("x")),
        ("one line in an open link", one_line("[the page](", "x")),
        ("one line in open emphasis", one_line("**", "word ")),
        ("one line in an open code span", one_line("`", "word ")),
        ("many open signs", repeat("*a _b ")),
        ("many open brackets", repeat("[a")),
        ("many closed signs", repeat("*a* _b_ ")),
        ("one line of spaces", repeat(" ")),
        ("one line of signs", repeat("- ")),
        ("one line of fence signs", repeat("`")),
        ("one line of digits", repeat("1")),
        ("one row", repeat("| a ")),
        ("one line of quote signs", repeat(">")),
        ("one paragraph", repeat("some words in a line\n")),
        (
            "one paragraph without a safe place",
            one_line("**", "some words in a line\n"),
        ),
        ("one paragraph of rows", repeat("| a | b |\n")),
        ("one list", repeat("- item\n")),
        (
            "one deep list",
            (0..2_000)
                .flat_map(|depth| {
                    [
                        "  ".repeat(depth),
                        "- a
"
                        .to_owned(),
                    ]
                })
                .collect(),
        ),
        ("one quote", repeat("> some words\n")),
        ("one table", one_line("| a |\n|---|\n", "| 1 |\n")),
        ("one fence", one_line("```\n", "code\n")),
        ("one card", one_line("```card\n", "code\n")),
        ("one card in a list", one_line("- ```card\n", "  code\n")),
        (
            "one card in a quote",
            one_line("> ```card\n", ">\n> code\n"),
        ),
        ("only blank lines", repeat("\n")),
        ("blank lines in a fence", one_line("```\n", "\n")),
        ("blank lines in a list", one_line("- a\n", "\n  b\n")),
    ]
}

#[test]
fn one_push_of_several_megabytes() {
    for (name, text) in texts(LONG) {
        check(name, || drop(whole(&text, End::Complete)));
    }
}

#[test]
fn one_character_for_each_push_with_a_flush() {
    for (name, text) in texts(LESS) {
        check(name, || {
            let mut cutter = Cutter::new(rules());
            let mut count = 0;
            for char in text.chars() {
                count += cutter.push(char.encode_utf8(&mut [0; 4])).len();
                count += cutter.flush().len();
            }
            count += cutter.finish(End::Complete).len();
            assert!(count > 0 || text.trim().is_empty(), "{name}");
        });
    }
}

#[test]
fn a_reader_follows_a_long_answer() {
    check("a long answer with a pace and a reader", || {
        let text = repeat(
            "## Title\n\nSome text. More text.\n\n- one\n- two\n\n",
            LESS,
        );
        let start = Instant::now();
        let mut pace = Pace::new(Cutter::new(rules()), Timing::default());
        let mut answer = Answer::new();
        let mut seen = 0;
        for (number, char) in (0..).zip(text.chars()) {
            let now = start + Duration::from_millis(number);
            answer.apply(pace.push(char.encode_utf8(&mut [0; 4]), now));
            while let Since::Changes(changes) = answer.changes_since(seen) {
                seen = changes.last;
            }
        }
        answer.apply(pace.finish(End::Complete));
        assert!(answer.last() > 1_000);
    });
}
