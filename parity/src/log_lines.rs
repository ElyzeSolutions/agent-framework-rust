//! Finds log lines and spans that can tell private data.
//!
//! The text of an error can repeat what a person, a model, a tool or a service wrote. So each value in a log line and on a span of our
//! crates must be one of these: a name, a number or another fact that its own name shows, a value that asks the switch for private data, or a value with a
//! reason in a comment. Everything else is a problem, so a new line cannot be forgotten.

mod value;

use std::fs;
use std::path::Path;

use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};

use crate::error::Error;
use crate::files;

const MACROS: [&str; 12] = [
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "event",
    "trace_span",
    "debug_span",
    "info_span",
    "warn_span",
    "error_span",
    "span",
];
/// How a comment starts that gives the reason.
const REASONS: [&str; 2] = ["safe in a log:", "safe in a span:"];

/// What is wrong with the log lines of the crates.
pub fn problems(root: &Path) -> Result<Vec<String>, Error> {
    let crates = root.join("crates");
    let mut problems = Vec::new();
    if !crates.is_dir() {
        return Ok(problems);
    }
    let mut folders = Vec::new();
    for entry in fs::read_dir(&crates).map_err(Error::file(&crates))? {
        let entry = entry.map_err(Error::file(&crates))?;
        folders.push(entry.file_name().to_string_lossy().into_owned());
    }
    folders.sort();
    for folder in folders {
        for file in files::below(&crates.join(&folder).join("src"), "rs")? {
            let name = format!("crates/{folder}/src/{file}");
            let path = root.join(&name);
            let text = files::read(&path)?;
            let tokens: TokenStream = text.parse().map_err(|error| Error::Rust {
                path,
                source: syn::Error::from(error),
            })?;
            let lines: Vec<&str> = text.lines().collect();
            let mut reader = Reader {
                file: &name,
                lines: &lines,
                problems: &mut problems,
            };
            reader.read(tokens);
        }
    }
    Ok(problems)
}

struct Reader<'a> {
    file: &'a str,
    lines: &'a [&'a str],
    problems: &'a mut Vec<String>,
}

impl Reader<'_> {
    fn read(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        for (at, token) in tokens.iter().enumerate() {
            let TokenTree::Group(group) = token else {
                continue;
            };
            let before = tokens.get(..at).unwrap_or_default();
            if is_log_line(before) {
                self.values(group, before, group.stream());
            } else if is_span_field(before) {
                let after_name = group
                    .stream()
                    .into_iter()
                    .skip_while(|token| !is_sign(token, ','));
                self.values(group, before, after_name.skip(1).collect());
            } else if is_attribute(before) && records_errors(group) {
                let line = group.span_open().start().line;
                self.problems.push(format!(
                    "{}:{line}: `#[instrument]` with `err` or `ret` tells the text of an error or a result, and without `skip_all` it \
                     tells the arguments. Write `#[instrument(skip_all)]`, or make the span with `info_span!`.",
                    self.file
                ));
            }
            self.read(group.stream());
        }
    }

    /// Reads the values that a log line or a span gets.
    fn values(&mut self, group: &Group, before: &[TokenTree], values: TokenStream) {
        let is_line = matches!(before, [.., TokenTree::Ident(name), _] if !name.to_string().ends_with("span"));
        let place = if is_line { "the log line" } else { "the span" };
        let start = before.iter().rev().nth(1);
        let start = start.map_or(1, |name| name.span().start().line);
        let end = group.span_close().end().line;
        let reasons = self.reasons(start, end);
        for word in value::unsafe_words(values) {
            if reasons.contains(&format!("`{word}`")) {
                continue;
            }
            self.problems.push(format!(
                "{}:{start}: {place} has `{word}`, and that can be private. For an error write `%log_text(&{word})`, for another \
                 text `%log_private(&{word})`, both from `agent_framework_core::telemetry`; with the switches of a run at hand, use the \
                 methods of `Telemetry`. When it never has a text of a person, a model, a tool or a service, write why above the line: \
                 `// Safe in a log: `{word}` is ...`, or `// Safe in a span: `{word}` is ...`",
                self.file
            ));
        }
    }

    /// The comments above a line and inside of it, when they give a reason.
    fn reasons(&self, start: usize, end: usize) -> String {
        let line = |number: &usize| self.lines.get(number.wrapping_sub(1)).copied();
        let is_comment = |text: &&str| text.trim_start().starts_with("//");
        let above = (1..start).rev();
        let above: Vec<&str> = above.map_while(|at| line(&at).filter(is_comment)).collect();
        let inside = (start..=end).filter_map(|at| line(&at).filter(is_comment));
        let text: Vec<&str> = above.into_iter().rev().chain(inside).collect();
        let text = text.join("\n");
        let lower = text.to_lowercase();
        let found = REASONS.iter().find_map(|reason| lower.find(reason));
        found
            .and_then(|at| text.get(at..))
            .unwrap_or_default()
            .to_owned()
    }
}

/// `warn!`, `tracing::warn!` or `log::warn!` stands before the brackets.
fn is_log_line(before: &[TokenTree]) -> bool {
    let mut back = before.iter().rev();
    let (Some(mark), Some(TokenTree::Ident(name))) = (back.next(), back.next()) else {
        return false;
    };
    let name = name.to_string();
    if !is_sign(mark, '!') || !MACROS.contains(&name.as_str()) {
        return false;
    }
    match (back.next(), back.next(), back.next()) {
        (Some(second), Some(first), Some(TokenTree::Ident(from)))
            if is_sign(second, ':') && is_sign(first, ':') =>
        {
            from == "tracing" || from == "log"
        }
        _ => true,
    }
}

/// `span.record`, `self.span.record`, `call.span().record` or `Span::current().record` stands before the brackets.
fn is_span_field(before: &[TokenTree]) -> bool {
    let [receiver @ .., dot, TokenTree::Ident(record)] = before else {
        return false;
    };
    let names = receiver.iter().rev().filter_map(|token| match token {
        TokenTree::Ident(name) => Some(name.to_string()),
        _ => None,
    });
    let is_span = |name: String| name == "span" || name == "current";
    record == "record" && is_sign(dot, '.') && names.take(1).any(is_span)
}

fn is_attribute(before: &[TokenTree]) -> bool {
    before.last().is_some_and(|token| is_sign(token, '#'))
}

/// The content of `#[...]`.
fn records_errors(attribute: &Group) -> bool {
    if attribute.delimiter() != Delimiter::Bracket {
        return false;
    }
    let tokens: Vec<TokenTree> = attribute.stream().into_iter().collect();
    let is_instrument =
        |token: &TokenTree| matches!(token, TokenTree::Ident(name) if name == "instrument");
    let Some(at) = tokens.iter().position(is_instrument) else {
        return false;
    };
    let Some(TokenTree::Group(settings)) = tokens.get(at + 1) else {
        return true;
    };
    let words: Vec<String> = settings
        .stream()
        .into_iter()
        .map(|token| token.to_string())
        .collect();
    let has = |word: &str| words.iter().any(|one| one == word);
    has("err") || has("ret") || !has("skip_all")
}

fn is_sign(token: &TokenTree, sign: char) -> bool {
    matches!(token, TokenTree::Punct(found) if found.as_char() == sign)
}
