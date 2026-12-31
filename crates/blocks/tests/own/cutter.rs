//! The cases of `cutter.json`.

use agent_framework_blocks::{Block, Cutter, End, Kind, Op};
use serde_json::Value;

use crate::support::{cases, collect, end, rules, str, text, whole};

fn check_blocks(name: &str, case: &Value, blocks: &[Block]) {
    let expected = case["blocks"].as_array().expect("blocks");
    assert_eq!(blocks.len(), expected.len(), "{name}: {blocks:#?}");
    for (block, expected) in blocks.iter().zip(expected) {
        let kind: Kind = serde_json::from_value(expected[0].clone()).expect("a kind");
        assert_eq!(
            (block.kind, block.text.as_str()),
            (kind, str(&expected[1])),
            "{name}"
        );
        let facts = &expected[2];
        let word = facts["language"].as_str().or(facts["name"].as_str());
        assert_eq!(block.name.as_deref(), word, "{name}");
        assert_eq!(
            block.end,
            Some(end(facts["end"].as_str().unwrap_or("complete"))),
            "{name}"
        );
        let defines: Vec<&str> = facts["defines"]
            .as_array()
            .into_iter()
            .flatten()
            .map(str)
            .collect();
        assert_eq!(block.defines, defines, "{name}");
        let broken = block.kind == Kind::Whole && block.end != Some(End::Complete);
        assert_eq!(block.valid, broken.then_some(false), "{name}");
    }
}

#[test]
fn each_step_gives_the_expected_text() {
    for case in cases(include_str!("cutter.json")) {
        let name = str(&case["name"]);
        let mut cutter = Cutter::new(rules());
        let mut all: Vec<Op> = Vec::new();
        for (number, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            let (ops, expected) = match str(&step[0]) {
                "push" => (cutter.push(str(&step[1])), &step[2]),
                "flush" => (cutter.flush(), &step[1]),
                "finish" => (cutter.finish(end(str(&step[1]))), &step[2]),
                other => panic!("{name}: unknown step {other}"),
            };
            assert_eq!(text(&ops), str(expected), "{name}, step {number}");
            all.extend(ops);
            if case["early"][0] == number {
                let open = |op: &Op| {
                    let word = case["early"][1].as_str();
                    matches!(op, Op::Open { kind: Kind::Whole, name, .. } if name.as_deref() == word)
                };
                assert!(
                    all.last().is_some_and(open),
                    "{name}: the block opens without text"
                );
            }
        }
        check_blocks(name, &case, &collect(all));
    }
}

#[test]
fn one_character_for_each_push_gives_the_same() {
    for case in cases(include_str!("cutter.json")) {
        let name = str(&case["name"]);
        let mut cutter = Cutter::new(rules());
        let mut all: Vec<Op> = Vec::new();
        let mut expected = String::new();
        for step in case["steps"].as_array().expect("steps") {
            match str(&step[0]) {
                "push" => {
                    for char in str(&step[1]).chars() {
                        all.extend(cutter.push(char.encode_utf8(&mut [0; 4])));
                    }
                    expected += str(&step[2]);
                }
                "flush" => {
                    all.extend(cutter.flush());
                    expected += str(&step[1]);
                }
                _ => {
                    all.extend(cutter.finish(end(str(&step[1]))));
                    expected += str(&step[2]);
                }
            }
        }
        assert_eq!(text(&all), expected, "{name}");
        check_blocks(name, &case, &collect(all));
    }
}

fn kinds(text: &str) -> Vec<(Kind, String)> {
    whole(text, End::Complete)
        .into_iter()
        .map(|block| (block.kind, block.text))
        .collect()
}

fn expect(text: &str, blocks: &[(Kind, &str)]) {
    let blocks: Vec<(Kind, String)> = blocks
        .iter()
        .map(|(kind, text)| (*kind, (*text).to_owned()))
        .collect();
    assert_eq!(kinds(text), blocks, "{text:?}");
}

#[test]
fn text_after_code_in_an_item_starts_a_paragraph() {
    // After the fence, the text is outside of the item for everybody who draws it.
    let list = "- run\n  ```sh\n  ls\n  ```\n";
    expect(
        &format!("{list}That is all."),
        &[(Kind::List, list), (Kind::Paragraph, "That is all.")],
    );
    // After text, it goes on with the text of the item.
    expect("- run\nit", &[(Kind::List, "- run\nit")]);
}

#[test]
fn a_registered_fence_in_a_list_goes_out_in_one_piece() {
    let mut cutter = Cutter::new(rules());
    assert_eq!(
        text(&cutter.push("- see\n\n  ```card\n  {\"a\":\n\n")),
        "- see\n"
    );
    assert_eq!(cutter.flush(), []);
    assert_eq!(
        text(&cutter.push("  1}\n  ```\n")),
        "\n  ```card\n  {\"a\":\n\n  1}\n  ```\n"
    );
    let ops = cutter.finish(End::Complete);
    assert!(
        matches!(ops[..], [Op::Close { valid: None, .. }]),
        "it is text of the list: {ops:?}"
    );
}

#[test]
fn a_registered_fence_in_a_quote_goes_out_in_one_piece() {
    let mut cutter = Cutter::new(rules());
    assert_eq!(
        text(&cutter.push("> See this.\n> ```card\n> {\n>\n> }\n")),
        ""
    );
    assert_eq!(text(&cutter.flush()), "> See this.\n");
    assert_eq!(
        text(&cutter.push("> ```\n>\n> B")),
        "> ```card\n> {\n>\n> }\n> ```\n"
    );
    assert_eq!(text(&cutter.finish(End::Complete)), ">\n> B");
}

#[test]
fn a_quote_goes_out_up_to_an_empty_line() {
    let mut cutter = Cutter::new(rules());
    assert_eq!(
        text(&cutter.push("> one\n> two\n>\n> three\n")),
        "> one\n> two\n"
    );
    assert_eq!(text(&cutter.push("\n")), ">\n> three\n");
}

#[test]
fn a_definition_ends_with_its_line() {
    expect(
        "[a]: /a\n[b c]: /b\ntext\n[d]: /d",
        &[
            (Kind::Definition, "[a]: /a\n"),
            (Kind::Definition, "[b c]: /b\n"),
            (Kind::Paragraph, "text\n[d]: /d"),
        ],
    );
}

#[test]
fn some_heads_of_a_table_stay_in_the_paragraph() {
    // Only a line that starts with a pipe sign starts a table. The browser draws the others as a table too.
    expect(
        "a | b\n--|--\n1 | 2\n\n",
        &[(Kind::Paragraph, "a | b\n--|--\n1 | 2\n")],
    );
    expect(
        "a\n|---|\n| b |\n|---|\n",
        &[(Kind::Paragraph, "a\n|---|\n| b |\n|---|\n")],
    );
    // These are no head for anybody.
    expect("a\n|\n|---|\n", &[(Kind::Paragraph, "a\n|\n|---|\n")]);
    expect(
        "a\n    | b |\n|---|\n",
        &[(Kind::Paragraph, "a\n    | b |\n|---|\n")],
    );
    expect(
        "> a\n| b |\n|---|\n",
        &[(Kind::Quote, "> a\n| b |\n|---|\n")],
    );
    expect(
        "| a | b |\n|---|\n",
        &[(Kind::Paragraph, "| a | b |\n|---|\n")],
    );
}

#[test]
fn a_card_that_the_limit_of_the_model_cuts_cannot_be_used() {
    let blocks = whole("```card\n{", End::Cut);
    assert_eq!(
        (blocks[0].end, blocks[0].valid),
        (Some(End::Interrupted), Some(false))
    );
}

#[test]
fn a_flush_gives_no_part_of_a_row_or_a_heading() {
    let flushed = |input: &str| {
        let mut cutter = Cutter::new(rules());
        let first = text(&cutter.push(input));
        (first, text(&cutter.flush()))
    };
    let pair = |first: &str, second: &str| (first.to_owned(), second.to_owned());
    assert_eq!(flushed("Text here\n| a | b |\n"), pair("", "Text here\n"));
    assert_eq!(
        flushed("Text here\n| a | b |\nmore words"),
        pair("", "Text here\n| a | b |\nmore ")
    );
    assert_eq!(
        flushed("Text here\n| a | b |\n:--"),
        pair("", "Text here\n")
    );
    assert_eq!(flushed("# A long title"), pair("", ""));
    assert_eq!(flushed("- | a. b | c"), pair("", ""));
    assert_eq!(flushed("- ```card"), pair("", ""));
    assert_eq!(flushed("- item\n  # A long ti"), pair("", "- item\n"));
    assert_eq!(
        flushed("- | a |\n  |---|\n  | 1. 2 "),
        pair("", "- | a |\n  |---|\n")
    );
    assert_eq!(flushed("[r]: https://a. example"), pair("", ""));
    assert_eq!(flushed("[a note] with text"), pair("", "[a note] with "));
}

#[test]
fn a_flush_waits_for_the_end_of_signs() {
    let flushed = |input: &str| {
        let mut cutter = Cutter::new(rules());
        cutter.push(input);
        text(&cutter.flush())
    };
    assert_eq!(flushed("a *b c"), "a ");
    assert_eq!(flushed("a *b* c"), "a *b* ");
    assert_eq!(flushed("a __b c__ d"), "a __b c__ ");
    assert_eq!(flushed("2 * 3 is x"), "2 * 3 is ");
    assert_eq!(
        flushed("the name snake_case is x"),
        "the name snake_case is "
    );
    assert_eq!(flushed("a ~~b c"), "a ");
    assert_eq!(flushed("a ~5 b c"), "a ~5 b ");
    assert_eq!(flushed("a ``b ` c`` d"), "a ``b ` c`` ");
    assert_eq!(flushed("a [b c](d \"e ) f\") g"), "a [b c](d \"e ) f\") ");
    assert_eq!(flushed("a [b c](d (e) f"), "a ");
    assert_eq!(flushed("a <https://b"), "a ");
    assert_eq!(flushed("a < b c"), "a < b ");
    assert_eq!(flushed("a \\*b c"), "a \\*b ");
    assert_eq!(flushed("a **b *c* d** e"), "a **b *c* d** ");
    assert_eq!(flushed("Is it? Yes it"), "Is it? ");
    assert_eq!(flushed("- [ ] open task"), "- [ ] open ");
}

#[test]
fn the_next_text_of_an_answer_goes_on_with_the_numbers() {
    let mut cutter = Cutter::starting_at(rules(), 7);
    cutter.push("A\n\nB");
    let ops = cutter.finish(End::Complete);
    assert_eq!(ops.last().map(Op::block), Some(8));
    assert_eq!(cutter.next_block(), 9);
    assert_eq!(cutter.push("# C\n")[0].block(), 9);
}
