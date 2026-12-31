//! The state of an answer and its readers.

use agent_framework_blocks::{
    Answer, Changes, Cutter, Edit, End, Kind, Op, Phase, Reason, Rewrite, Since, blocks,
};
use serde_json::json;

use crate::random::Random;
use crate::reader::Reader;
use crate::support::rules;

fn changes(since: Since) -> Changes {
    if let Since::Changes(changes) = since {
        changes
    } else {
        panic!("no changes: {since:?}")
    }
}

fn all_text(answer: &Answer) -> Vec<(u64, &str)> {
    answer
        .blocks()
        .map(|block| (block.block, block.text.as_str()))
        .collect()
}

fn ends(answer: &Answer) -> Vec<Option<End>> {
    answer.blocks().map(|block| block.end).collect()
}

/// Cuts a text into the last part of an answer.
fn write(answer: &mut Answer, text: &str, end: End) {
    let mut cutter = Cutter::starting_at(rules(), answer.next_block());
    answer.apply(cutter.push(text));
    answer.apply(cutter.finish(end));
}

#[test]
fn a_slow_reader_gets_one_event() {
    let mut answer = Answer::new();
    let mut cutter = Cutter::new(rules());
    for text in ["- a\n- ", "b\n- ", "c\n- ", "d\n- "] {
        answer.apply(cutter.push(text));
        answer.apply(cutter.flush());
    }
    answer.apply(cutter.finish(End::Complete));
    assert_eq!(answer.last(), 5);
    let ops = vec![
        Edit::Part {
            part: 0,
            phase: Phase::Answer,
        },
        Edit::Open {
            block: 0,
            part: 0,
            kind: Kind::List,
            name: None,
        },
        Edit::Text {
            block: 0,
            text: "- a\n- b\n- c\n- d\n- ".to_owned(),
        },
        Edit::Close {
            block: 0,
            end: End::Complete,
            defines: Vec::new(),
            valid: None,
        },
    ];
    assert_eq!(
        answer.changes_since(0),
        Since::Changes(Changes {
            first: 1,
            last: 5,
            ops
        })
    );
    assert_eq!(answer.changes_since(5), Since::Nothing);
}

/// The steps of a run with a comment, a tool, a table, a card and an answer.
fn run() -> Vec<Answer> {
    let mut answer = Answer::new();
    let mut states = vec![answer.clone()];
    let first = answer.start_part(Phase::Answer);
    let mut cutter = Cutter::new(rules());
    for text in ["I look ", "at it.\n\nIn all"] {
        answer.apply(cutter.push(text));
        answer.apply(cutter.flush());
        states.push(answer.clone());
    }
    answer.apply(cutter.finish(End::Complete));
    states.push(answer.clone());
    // The model calls a tool, so the text before it was a comment.
    answer.set_phase(first, Phase::Comment);
    states.push(answer.clone());
    answer.start_part(Phase::Answer);
    states.push(answer.clone());
    for text in [
        "| a |\n|---|\n",
        "| 1 |\n| 2",
        " |\n\n```card\n{",
        "}\n```\n",
        "\nSee [x][r].\n\n[r]: /a\n\nDo",
    ] {
        answer.apply(cutter.push(text));
        states.push(answer.clone());
    }
    answer.apply(cutter.finish(End::Complete));
    states.push(answer);
    states
}

#[test]
fn a_reader_can_lose_the_line_after_each_event() {
    let states = run();
    let end = states.last().expect("a state");
    for lost in 0..states.len() {
        for back in lost..states.len() {
            // This one keeps what it has, and reads on.
            let mut keeps = Reader::default();
            // This one connects again and takes the full state.
            let mut starts = Reader::default();
            for state in &states[..=lost] {
                keeps.read(state);
            }
            keeps.check(&states[lost]);
            starts.start(&states[back].state());
            for state in &states[back..] {
                keeps.read(state);
                keeps.check(state);
                starts.read(state);
                starts.check(state);
            }
            assert_eq!(keeps.parts, starts.parts);
        }
    }
    assert_eq!(end.blocks().count(), 7);
}

#[test]
fn another_process_reads_only_the_store() {
    let states = run();
    let store = |answer: &Answer| serde_json::to_string(answer).expect("JSON");
    let load = |text: &str| serde_json::from_str::<Answer>(text).expect("an answer");
    let mut other = load(&store(&states[0]));
    let mut reader = Reader::default();
    for state in &states {
        let stored = load(&store(state));
        assert_eq!(stored.state(), state.state());
        assert_eq!(stored.next_block(), state.next_block());
        let state_events = |reader: &Reader| {
            reader
                .events
                .iter()
                .filter(|event| event.contains("pieces"))
                .count()
        };
        let before = state_events(&reader);
        other.follow(stored);
        reader.read(&other);
        assert_eq!(
            state_events(&reader),
            before,
            "the reader gets only what is new"
        );
        reader.check(state);
    }
    // A process that starts now knows no earlier change.
    assert_eq!(load(&store(&states[5])).changes_since(1), Since::Everything);
}

#[test]
fn a_text_before_a_tool_becomes_a_comment() {
    let mut answer = Answer::new();
    let mut cutter = Cutter::new(rules());
    answer.apply(cutter.push("Let me look"));
    answer.apply(cutter.finish(End::Complete));
    answer.set_phase(0, Phase::Comment);
    answer.start_part(Phase::Answer);
    answer.apply(cutter.push("Done."));
    answer.apply(cutter.finish(End::Complete));
    let state = serde_json::to_value(&answer.state()[0].parts).expect("JSON");
    let expected = json!([
        {"kind": "text", "part": 0, "phase": "comment", "blocks": [
            {"block": 0, "kind": "paragraph", "text": "Let me look", "end": "complete"},
        ]},
        {"kind": "text", "part": 1, "phase": "answer", "blocks": [
            {"block": 1, "kind": "paragraph", "text": "Done.", "end": "complete"},
        ]},
    ]);
    assert_eq!(state, expected);
}

#[test]
fn a_marked_comment_is_never_in_the_answer() {
    let mut answer = Answer::new();
    answer.start_part(Phase::Comment);
    write(&mut answer, "I read the file.\n\nNow", End::Complete);
    let phases = |ops: &[Edit]| {
        let phase = |op: &Edit| {
            if let Edit::Part { phase, .. } = op {
                Some(*phase)
            } else {
                None
            }
        };
        ops.iter().filter_map(phase).collect::<Vec<_>>()
    };
    assert_eq!(
        phases(&changes(answer.changes_since(0)).ops),
        [Phase::Comment]
    );
    assert!(
        answer.state()[0]
            .parts
            .iter()
            .all(|part| part.phase == Phase::Comment)
    );
}

#[test]
fn an_equal_final_text_changes_nothing() {
    let mut answer = Answer::new();
    write(&mut answer, "A\n\nB\n\n", End::Complete);
    assert_eq!(answer.compare("A\n\nB\n\n", rules()), None);
}

#[test]
fn a_different_final_text_replaces_the_changed_blocks() {
    let mut answer = Answer::new();
    write(&mut answer, "A\n\nB", End::Complete);
    let mut reader = Reader::default();
    reader.read(&answer);
    let last = answer.last();
    let rewrite = answer.compare("A\n\nC", rules()).expect("another text");
    assert_eq!(rewrite.withdraw, Some(1));
    answer.settle(rewrite);
    assert_eq!(answer.last(), last + 1, "one change");
    assert_eq!(all_text(&answer), [(0, "A\n"), (2, "\nC")]);
    let ops = changes(answer.changes_since(last)).ops;
    assert_eq!(
        ops[0],
        Edit::Withdraw {
            block: 1,
            reason: Reason::Rewritten
        }
    );
    reader.read(&answer);
    reader.check(&answer);
    // A reader that never had the block does not hear of it.
    let ops = changes(answer.changes_since(0)).ops;
    assert!(
        !ops.iter().any(|op| matches!(op, Edit::Withdraw { .. })),
        "{ops:?}"
    );
}

#[test]
fn a_final_text_only_adds_to_an_open_block() {
    let mut answer = Answer::new();
    let mut cutter = Cutter::new(rules());
    answer.apply(cutter.push("A\n\nHalf of it"));
    answer.apply(cutter.flush());
    let rewrite = answer
        .compare("A\n\nHalf of it is there.\n\nC", rules())
        .expect("more text");
    assert_eq!(rewrite.withdraw, None);
    assert_eq!(
        rewrite.ops[0],
        Op::Text {
            block: 1,
            text: "it is there.\n".to_owned()
        }
    );
    answer.settle(rewrite);
    assert_eq!(
        all_text(&answer),
        [(0, "A\n"), (1, "\nHalf of it is there.\n"), (2, "\nC")]
    );
}

#[test]
fn a_final_text_changes_only_the_last_part() {
    let mut answer = Answer::new();
    answer.start_part(Phase::Comment);
    write(&mut answer, "A", End::Complete);
    answer.start_part(Phase::Answer);
    write(&mut answer, "B", End::Complete);
    assert_eq!(answer.compare("B", rules()), None);
    let Rewrite { withdraw, .. } = answer.compare("", rules()).expect("no text");
    assert_eq!(withdraw, Some(1));
}

#[test]
fn a_stop_keeps_the_text() {
    let mut answer = Answer::new();
    write(&mut answer, "# A\n\nB\n\n- c\n\nHalf of", End::Interrupted);
    let complete = Some(End::Complete);
    assert_eq!(
        ends(&answer),
        [complete, complete, complete, Some(End::Interrupted)]
    );
    let text = serde_json::to_string(&answer).expect("JSON");
    let again: Answer = serde_json::from_str(&text).expect("an answer");
    assert_eq!(again.state(), answer.state());
}

#[test]
fn readers_never_get_the_text_of_a_wrong_card() {
    let half = |answer: &mut Answer| write(answer, "A\n\n```card\n{\"secret\":", End::Complete);
    // The card is complete, but the check of the program says no.
    let refused = |answer: &mut Answer| {
        let mut cutter = Cutter::new(rules());
        let mut ops = cutter.push("A\n\n```card\n{\"secret\":1}\n```\n");
        for op in &mut ops {
            if let Op::Close {
                valid, block: 1, ..
            } = op
            {
                *valid = Some(false);
            }
        }
        answer.apply(ops);
    };
    for make in [&half as &dyn Fn(&mut Answer), &refused] {
        let mut answer = Answer::new();
        make(&mut answer);
        let mut reader = Reader::default();
        reader.read(&answer);
        reader.check(&answer);
        reader.start(&answer.state());
        assert!(!reader.events.concat().contains("secret"));
        assert_eq!(reader.parts[0]["blocks"][1]["valid"], false);
        assert!(
            serde_json::to_string(&answer)
                .expect("JSON")
                .contains("secret"),
            "the store keeps it"
        );
    }
}

#[test]
fn a_card_comes_in_one_event() {
    let mut answer = Answer::new();
    let mut cutter = Cutter::new(rules());
    answer.apply(cutter.push("```card\n{\n"));
    let open = answer.last();
    assert!(matches!(
        changes(answer.changes_since(0)).ops[..],
        [Edit::Part { .. }, Edit::Open { .. }]
    ));
    answer.apply(cutter.push("}\n```\n"));
    let ops = changes(answer.changes_since(open)).ops;
    assert!(
        matches!(ops[..], [Edit::Text { .. }, Edit::Close { .. }]),
        "{ops:?}"
    );
}

#[test]
fn a_refused_block_goes_away_with_all_after_it() {
    let mut answer = Answer::new();
    let mut cutter = Cutter::new(rules());
    answer.apply(cutter.push("A\n\nB\n\nC\n\nHalf of the"));
    answer.apply(cutter.flush());
    answer.withdraw(1, Reason::Refused);
    // The rest of the open block has no place any more.
    answer.apply(cutter.finish(End::Complete));
    assert_eq!(all_text(&answer), [(0, "A\n")]);
    assert_eq!(answer.next_block(), 4, "no number comes back");
    let text = serde_json::to_string(&answer).expect("JSON");
    let again: Answer = serde_json::from_str(&text).expect("an answer");
    assert_eq!(again.next_block(), 4);
}

#[test]
fn a_reader_with_a_wrong_number_starts_again() {
    let states = run();
    let mut reader = Reader::default();
    reader.read(&states[2]);
    reader.last += 100;
    reader.read(&states[2]);
    reader.check(&states[2]);
    // It misses one event. The next one does not fit, so it takes the state.
    let next = changes(states[9].changes_since(states[8].last()));
    assert_ne!(next.first, reader.last + 1);
    reader.start(&states[9].state());
    reader.check(&states[9]);
}

#[test]
fn the_cutter_goes_on_in_another_process_after_each_push() {
    for seed in 0..5_000 {
        let mut random = Random::new(seed);
        let text = random.wild();
        let mut one = Cutter::new(rules());
        let mut other = one.clone();
        for part in random.cut(&text) {
            assert_eq!(one.push(part), other.push(part));
            assert_eq!(one.flush(), other.flush());
            let saved = serde_json::to_string(&other).expect("JSON");
            other = serde_json::from_str(&saved).expect("a cutter");
            assert_eq!(one, other);
        }
        assert_eq!(one.finish(End::Complete), other.finish(End::Complete));
    }
}

#[test]
fn a_block_has_a_short_json() {
    let block = blocks("[r]: /a", rules()).remove(0);
    let expected = json!({"block": 0, "kind": "definition", "text": "[r]: /a", "end": "complete", "defines": ["r"]});
    assert_eq!(serde_json::to_value(block).expect("JSON"), expected);
}
