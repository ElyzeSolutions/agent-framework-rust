//! Joining a whole stream at once gives the same as adding one part after the other.

use agent_framework_types::{
    Annotation, ChatResponse, ChatResponseUpdate, Content, ContentKind, ErrorKind, Raw,
};
use serde_json::json;

use super::{data, reasoning, with_properties};

const ALONE: &str = "data:application/octet-stream;base64,AA==";

/// The simple way: add each part to the one before it, and begin again where two parts do not join.
fn one_by_one(contents: &[Content]) -> Vec<Content> {
    let mut done: Vec<Content> = Vec::new();
    for content in contents {
        if let Some(last) = done.last_mut()
            && !matches!(content.kind, ContentKind::Data(_))
            && last.type_name() == content.type_name()
            && kind_of_output(last) == kind_of_output(content)
        {
            match last.join(content.clone()) {
                Ok(()) => continue,
                Err(error) => assert_eq!(error.kind(), ErrorKind::AdditionMismatch),
            }
        }
        let mut first = content.clone();
        first.raw.clear();
        done.push(first);
    }
    done
}

fn kind_of_output(content: &Content) -> Option<&str> {
    content
        .additional_properties
        .get("model_output_kind")?
        .as_str()
}

fn assert_same(stream: Vec<Content>) {
    let expected = one_by_one(&stream);
    let response = ChatResponse::from_updates([ChatResponseUpdate::new(stream)]).unwrap();
    let actual = response
        .messages
        .into_iter()
        .flat_map(|message| message.contents);
    let actual: Vec<_> = actual.collect();
    assert_eq!(actual, expected);
    // Raw values do not count when contents are compared.
    let raw = |contents: &[Content]| -> Vec<Vec<u64>> {
        contents
            .iter()
            .map(|content| content.raw.all().copied().collect())
            .collect()
    };
    assert_eq!(raw(&actual), raw(&expected));
}

fn citation(number: u64) -> Annotation {
    Annotation::citation().with("url", format!("https://x/{number}"))
}

fn with_raw(mut content: Content, numbers: &[u64]) -> Content {
    for number in numbers {
        content.raw.append(Raw::new(*number));
    }
    content
}

#[test]
fn test_coalesce_matches_repeated_add() {
    for make in [
        |text: String| Content::text(text),
        |text: String| Content::reasoning(text),
    ] {
        let part = |number: u64| make(format!("chunk{number} "));
        assert_same((0..5).map(part).collect());
        assert_same(vec![
            with_raw(with_properties(part(0), &json!({"a": 1})), &[0]),
            with_raw(with_properties(part(1), &json!({"a": 2, "b": 1})), &[1]),
            part(2),
            with_raw(part(3), &[3]),
        ]);
        assert_same(vec![
            part(0).with_annotation(citation(1)),
            part(1),
            part(2).with_annotation(citation(2)),
        ]);
        assert_same(vec![part(0), part(1).with_annotation(citation(2)), part(2)]);
        assert_same(vec![part(0), data(ALONE), part(1), part(2)]);
        assert_same(vec![with_raw(part(0), &[0])]);
    }

    let refusal = json!({"model_output_kind": "refusal"});
    assert_same(vec![
        Content::text("chunk0 "),
        with_properties(Content::text("chunk1 "), &refusal),
        with_properties(Content::text("chunk2 "), &refusal),
        Content::text("chunk3 "),
    ]);
    assert_same(vec![
        reasoning(Some("rs_a"), Some("chunk0 "), None),
        reasoning(Some("rs_a"), Some("chunk1 "), None),
        reasoning(Some("rs_b"), Some("chunk2 "), None),
        reasoning(None, Some("chunk3 "), None),
    ]);
    let full = json!({"reasoning_text": true});
    assert_same(vec![
        with_properties(Content::reasoning("chunk0 "), &full),
        Content::reasoning("chunk1 "),
        with_properties(Content::reasoning("chunk2 "), &full),
    ]);
}

/// Numbers that look random and are the same in each run.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % end
    }

    fn percent(&mut self, chance: u64) -> bool {
        self.below(100) < chance
    }

    fn pick<T: Copy, const N: usize>(&mut self, values: [T; N]) -> T {
        values[usize::try_from(self.below(N as u64)).unwrap()]
    }
}

fn random_part(numbers: &mut Numbers, is_text: bool) -> Content {
    let mut content = if is_text {
        Content::text(numbers.pick(["", "x", "y "]))
    } else {
        let id = numbers.pick([None, Some(""), Some("rs_a"), Some("rs_b")]);
        reasoning(id, numbers.pick([None, Some(""), Some("t ")]), None)
    };
    if numbers.percent(50) {
        let (key, value) = (numbers.pick(["a", "b"]), numbers.below(4));
        content = content.with_property(key, value);
        if is_text && numbers.percent(20) {
            let kind = numbers.pick(["refusal", "regular"]);
            content = content.with_property("model_output_kind", kind);
        }
        if !is_text && numbers.percent(30) {
            content = content.with_property("reasoning_text", true);
        }
    }
    if numbers.percent(30) {
        content = content.with_annotation(citation(numbers.below(10)));
    }
    if numbers.percent(40) {
        let raw = [numbers.below(6), numbers.below(6)];
        content = with_raw(content, &raw[..numbers.pick([1, 2])]);
    }
    content
}

#[test]
fn test_coalesce_matches_repeated_add_fuzz() {
    let mut numbers = Numbers(20_261_002);
    for is_text in [true, false] {
        for _ in 0..300 {
            let length = numbers.below(9);
            let mut stream: Vec<_> = (0..length)
                .map(|_| random_part(&mut numbers, is_text))
                .collect();
            if length > 0 && numbers.percent(30) {
                let place = usize::try_from(numbers.below(length)).unwrap();
                stream.insert(place, data(ALONE));
            }
            assert_same(stream);
        }
    }
}
