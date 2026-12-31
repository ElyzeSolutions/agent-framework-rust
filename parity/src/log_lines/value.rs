//! Which values of a log line or a span are safe.

use std::collections::BTreeSet;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::is_sign;

/// These ask the switch for private data, or give only a kind.
const ASKING: [&str; 3] = ["log_text", "log_private", "error_name"];

/// Methods that give the same value in another form. What stands before them counts.
const PASSING: &[&str] = &[
    "as_deref",
    "as_ref",
    "as_str",
    "as_u16",
    "borrow",
    "clone",
    "display",
    "get",
    "is_some",
    "path",
    "to_string",
    "unwrap_or_default",
];

/// The last word of the name of a value that is a fact and no text: what it is, how many, how long.
const FACTS: &[&str] = &[
    // What it is.
    "category",
    "class",
    "code",
    "decision",
    "kind",
    "level",
    "mode",
    "operation",
    "outcome",
    "phase",
    "role",
    "state",
    "status",
    "type",
    // Which one it is, in words of the program.
    "agent",
    "host",
    "model",
    "analyzer",
    "container",
    "evaluator",
    "executor",
    "id",
    "ids",
    "name",
    "names",
    "provider",
    "server",
    "store",
    "strategy",
    "tool",
    "variable",
    "workflow",
    // How many, how long and where.
    "after",
    "attempt",
    "before",
    "bytes",
    "calls",
    "column",
    "count",
    "elapsed",
    "failures",
    "index",
    "input_tokens",
    "iteration",
    "len",
    "limit",
    "line",
    "ms",
    "number",
    "port",
    "questions",
    "rejected",
    "round",
    "seconds",
    "size",
    "tokens",
    "total",
    "tries",
];

const NUMBERS: [&str; 12] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i32", "i64", "i128", "isize", "f32", "f64",
];

/// The names of the values that can be private, each one time.
pub(super) fn unsafe_words(line: TokenStream) -> BTreeSet<String> {
    let mut words = BTreeSet::new();
    read(line, &mut words);
    words
}

fn read(line: TokenStream, words: &mut BTreeSet<String>) {
    let tokens: Vec<TokenTree> = line.into_iter().collect();
    for part in tokens.split(|token| is_sign(token, ',')) {
        match part {
            [] => {}
            // Fields in brackets of their own: `{ error.type = kind }`.
            [TokenTree::Group(group)] if group.delimiter() == Delimiter::Brace => {
                read(group.stream(), words);
            }
            // `target: "x"` and `parent: span` are no values.
            [TokenTree::Ident(_), colon, next, ..]
                if is_sign(colon, ':') && !is_sign(next, ':') => {}
            // A text that is put together of values.
            [.., TokenTree::Ident(make), mark, TokenTree::Group(parts)]
                if make == "format_args" && is_sign(mark, '!') =>
            {
                read(parts.stream(), words);
            }
            [TokenTree::Literal(text)] => words.extend(captures(&text.to_string())),
            _ => words.extend(unsafe_word(value_of(part))),
        }
    }
}

/// `x` of `name = %x`, `%x` and `x`.
fn value_of(part: &[TokenTree]) -> &[TokenTree] {
    let is_equal = |at: usize| {
        let near = |at: Option<usize>| at.and_then(|at| part.get(at));
        let is_part = |token: Option<&TokenTree>, signs: &[char]| {
            token.is_some_and(|token| signs.iter().any(|sign| is_sign(token, *sign)))
        };
        is_part(part.get(at), &['='])
            && !is_part(near(at.checked_sub(1)), &['=', '<', '>', '!'])
            && !is_part(part.get(at + 1), &['=', '>'])
    };
    let start = (0..part.len())
        .find(|at| is_equal(*at))
        .map_or(0, |at| at + 1);
    let value = part.get(start..).unwrap_or_default();
    match value {
        [sign, rest @ ..] if is_sign(sign, '%') || is_sign(sign, '?') => rest,
        _ => value,
    }
}

/// The word that makes the value unsafe, or `None` for a safe one.
fn unsafe_word(value: &[TokenTree]) -> Option<String> {
    if let [] | [TokenTree::Literal(_)] = value {
        return None;
    }
    // A field that gets its value later, and an answer yes or no.
    if let [TokenTree::Ident(word)] = value
        && (word == "Empty" || word == "true" || word == "false")
    {
        return None;
    }
    if has_word(value, &ASKING) {
        return None;
    }
    if let [.., TokenTree::Ident(cast), TokenTree::Ident(number)] = value
        && cast == "as"
        && NUMBERS.contains(&number.to_string().as_str())
    {
        return None;
    }
    if makes_number(value) {
        return None;
    }
    let mut rest = value;
    loop {
        let (last, before) = rest.split_last()?;
        rest = before;
        let TokenTree::Ident(name) = last else {
            continue;
        };
        let name = name.to_string();
        if !PASSING.contains(&name.as_str()) || rest.is_empty() {
            return (!is_fact(&name)).then_some(name);
        }
    }
}

/// `i64::from(size)` and `size.map(i64::from)`.
fn makes_number(value: &[TokenTree]) -> bool {
    match value {
        [TokenTree::Ident(number), colon, ..] if is_sign(colon, ':') => {
            NUMBERS.contains(&number.to_string().as_str())
        }
        [.., TokenTree::Ident(map), TokenTree::Group(change)] if map == "map" => {
            let change: Vec<TokenTree> = change.stream().into_iter().collect();
            makes_number(&change)
        }
        _ => false,
    }
}

/// True when one of these words is in the value, also inside of brackets.
fn has_word(value: &[TokenTree], words: &[&str]) -> bool {
    value.iter().any(|token| match token {
        TokenTree::Ident(name) => words.contains(&name.to_string().as_str()),
        TokenTree::Group(group) => {
            let inside: Vec<TokenTree> = group.stream().into_iter().collect();
            has_word(&inside, words)
        }
        _ => false,
    })
}

fn is_fact(name: &str) -> bool {
    let name = name.trim_start_matches("r#");
    // A constant is a text of the program.
    let is_constant = name.len() > 1 && !name.chars().any(char::is_lowercase);
    let is_question = name.starts_with("is_") || name.starts_with("has_");
    let is_known = FACTS.iter().any(|fact| {
        let start = name.strip_suffix(fact);
        start.is_some_and(|start| start.is_empty() || start.ends_with('_'))
    });
    is_constant || is_question || is_known
}

/// The unsafe names in the brackets of a text: `x` of `"{x:?}"`.
fn captures(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let text = text.replace("{{", "").replace("}}", "");
    for part in text.split('{').skip(1) {
        let inside = part.split('}').next().unwrap_or_default();
        let name = inside.split(':').next().unwrap_or_default().trim();
        let is_place = name.chars().all(|sign| sign.is_ascii_digit());
        if !is_place && !is_fact(name) {
            words.push(name.to_owned());
        }
    }
    words
}
