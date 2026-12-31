//! Small helpers for all tests.

use agent_framework_blocks::{Answer, Block, Cutter, End, Op, Rules};
use serde_json::Value;

/// The rules of all cases: a fence with the name `card` goes out in one piece.
pub fn rules() -> Rules {
    Rules::new().whole("card")
}

pub fn end(name: &str) -> End {
    serde_json::from_value(name.into()).expect("the name of an end")
}

/// All text of some operations.
pub fn text(ops: &[Op]) -> String {
    let text = |op: &Op| {
        if let Op::Text { text, .. } = op {
            Some(text.clone())
        } else {
            None
        }
    };
    ops.iter().filter_map(text).collect()
}

/// The blocks after some operations. This checks also that the operations are in a right order.
pub fn collect(ops: Vec<Op>) -> Vec<Block> {
    let mut open: Option<u64> = None;
    let mut next = 0;
    for op in &ops {
        match op {
            Op::Open { block, .. } => {
                assert_eq!((open, *block), (None, next), "one block after the other");
                open = Some(*block);
                next += 1;
            }
            Op::Text { block, text } => {
                assert_eq!(open, Some(*block), "text for the open block");
                assert!(!text.is_empty(), "no empty text");
            }
            Op::Close { block, .. } => {
                assert_eq!(open.take(), Some(*block), "the open block closes");
            }
            _ => panic!("an operation that this test does not know: {op:?}"),
        }
    }
    assert_eq!(open, None, "all blocks are closed");
    let mut answer = Answer::new();
    answer.apply(ops);
    answer.blocks().cloned().collect()
}

/// The blocks of a text that arrives in one piece.
pub fn whole(text: &str, last: End) -> Vec<Block> {
    let mut cutter = Cutter::new(rules());
    let mut ops = cutter.push(text);
    ops.extend(cutter.finish(last));
    collect(ops)
}

/// The text without the blank lines at its end.
pub fn without_end(text: &str) -> &str {
    let lines = text.split_inclusive('\n');
    let mut keep = 0;
    let mut at = 0;
    for line in lines {
        at += line.len();
        if line.contains(|char| !matches!(char, ' ' | '\t' | '\r' | '\n')) {
            keep = at;
        }
    }
    &text[..keep]
}

/// The cases of a file.
pub fn cases(file: &str) -> Vec<Value> {
    let cases: Vec<Value> = serde_json::from_str(file).expect("a list of cases");
    assert_ne!(cases.len(), 0, "no cases");
    cases
}

pub fn str(value: &Value) -> &str {
    value.as_str().expect("a text")
}
