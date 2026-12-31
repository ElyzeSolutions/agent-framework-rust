//! What is always true, for many random texts and for the inputs of T3 Code.
//!
//! The work that grows only with the new text is in `long.rs`.

use agent_framework_blocks::{Answer, Block, Cutter, End, Kind, Op, blocks};
use serde_json::Value;

use crate::markdown::draw;
use crate::random::Random;
use crate::support::{collect, rules, whole, without_end};

const ROUNDS: u64 = 60_000;

/// The inputs of T3 Code. Its expected cuts are not used: here, rows and lines of code go out one by one.
fn t3_code() -> Vec<String> {
    let file: Value = serde_json::from_str(include_str!("t3code.json")).expect("two lists");
    let list = |name: &str| -> Vec<String> {
        serde_json::from_value(file[name].clone()).expect("a list of texts")
    };
    [list("stream"), list("blocks")].concat()
}

fn all_texts() -> impl Iterator<Item = String> {
    let random = (0..ROUNDS).map(|seed| {
        let mut random = Random::new(seed);
        if seed % 2 == 0 {
            random.plain()
        } else {
            random.wild()
        }
    });
    t3_code().into_iter().chain(random)
}

fn together(blocks: &[Block]) -> String {
    blocks.iter().map(|block| block.text.as_str()).collect()
}

#[test]
fn the_blocks_together_are_the_text() {
    for text in all_texts() {
        let blocks = whole(&text, End::Complete);
        assert_eq!(together(&blocks), without_end(&text), "{text:?}");
    }
}

/// Gives the parts to a cutter, sometimes with a `flush` between them.
fn in_parts(parts: &[&str], random: &mut Random, flushes: usize, last: End) -> Vec<Block> {
    let mut cutter = Cutter::new(rules());
    let mut ops: Vec<Op> = Vec::new();
    for part in parts {
        ops.extend(cutter.push(part));
        if random.below(4) < flushes {
            ops.extend(cutter.flush());
        }
    }
    ops.extend(cutter.finish(last));
    collect(ops)
}

#[test]
fn the_parts_and_a_flush_do_not_change_the_blocks() {
    let ends = [End::Complete, End::Interrupted, End::Cut]
        .into_iter()
        .cycle();
    for ((seed, text), last) in (0..).zip(all_texts()).zip(ends) {
        let expected = whole(&text, last);
        let mut random = Random::new(seed);
        let mut characters: Vec<&str> = text.split("").collect();
        characters.retain(|part| !part.is_empty());
        for flushes in [0, 2, 4] {
            let blocks = in_parts(&characters, &mut random, flushes, last);
            assert_eq!(
                blocks, expected,
                "one character for each push, {flushes} of 4 with a flush: {text:?}"
            );
            let parts = random.cut(&text);
            let blocks = in_parts(&parts, &mut random, flushes, last);
            assert_eq!(blocks, expected, "{parts:?}, {flushes} of 4 with a flush");
        }
    }
}

#[test]
fn live_blocks_and_stored_blocks_are_equal() {
    for (seed, text) in (0..).zip(all_texts()) {
        let mut random = Random::new(seed);
        let parts = random.cut(&text);
        let live = in_parts(&parts, &mut random, 1, End::Complete);
        // A store keeps the text. The blocks of this text are the same again.
        assert_eq!(blocks(&together(&live), rules()), live, "{text:?}");
    }
}

#[test]
fn text_that_is_out_never_changes_with_later_text() {
    for seed in 0..ROUNDS / 10 {
        let text = Random::new(seed).wild();
        let all = whole(&text, End::Complete);
        for (at, _) in text.char_indices() {
            let mut cutter = Cutter::new(rules());
            let mut ops = cutter.push(&text[..at]);
            ops.extend(cutter.flush());
            let mut answer = Answer::new();
            answer.apply(ops);
            for (early, late) in answer.blocks().zip(&all) {
                assert_eq!(
                    (early.kind, &early.name),
                    (late.kind, &late.name),
                    "{text:?} at {at}"
                );
                assert!(late.text.starts_with(&early.text), "{text:?} at {at}");
                if early.end.is_some() {
                    assert_eq!(early, late, "{text:?} at {at}");
                }
            }
        }
    }
}

#[test]
fn a_flush_gives_no_half_line_of_code_or_table_and_no_half_card() {
    for seed in 0..ROUNDS {
        let text = Random::new(seed).wild();
        let mut cutter = Cutter::new(rules());
        let mut ops = cutter.push(&text);
        ops.extend(cutter.flush());
        let mut answer = Answer::new();
        answer.apply(ops);
        for block in answer.blocks() {
            match block.kind {
                Kind::Whole => assert!(block.text.is_empty() || block.end.is_some(), "{text:?}"),
                Kind::Paragraph | Kind::List | Kind::Quote => {}
                _ => assert!(block.text.ends_with('\n'), "{text:?}"),
            }
        }
    }
}

#[test]
fn each_block_can_be_drawn_alone() {
    let random = (0..ROUNDS * 2).map(|seed| Random::new(seed).plain());
    // HTML, mathematics and definitions can reach over several blocks.
    let alone = |text: &String| {
        !["<", "]:", "$$", "\\["]
            .iter()
            .any(|sign| text.contains(sign))
    };
    for text in random.chain(t3_code().into_iter().filter(alone)) {
        let blocks = whole(&text, End::Complete);
        let drawn: String = blocks.iter().map(|block| draw(&block.text)).collect();
        assert_eq!(drawn, draw(&text), "{text:?}\n{blocks:#?}");
    }
}
