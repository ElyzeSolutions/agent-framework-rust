//! Log lines and spans that can tell private data, and the ways to write them.

use crate::compare::complete;

/// The problems of a crate with this source.
fn problems(source: &str) -> String {
    let ours = complete();
    ours.write("crates/a/src/deep/part.rs", source);
    let (_, output, errors) = ours.parity(&["check"]);
    format!("{output}{errors}")
}

fn line(line: &str) -> String {
    format!("fn log() {{\n    {line}\n}}\n")
}

#[track_caller]
fn assert_wrong(text: &str, word: &str) {
    let problems = problems(&line(text));
    let start = format!("crates/a/src/deep/part.rs:2: the log line has `{word}`");
    assert!(problems.contains(&start), "{text}\n{problems}");
}

#[track_caller]
fn assert_right(text: &str) {
    let ours = complete();
    ours.write("crates/a/src/deep/part.rs", &line(text));
    let (code, output, errors) = ours.parity(&["check"]);
    assert_eq!(code, 0, "{text}\n{output}{errors}");
}

#[test]
fn the_text_of_an_error_is_found_in_each_form() {
    for text in [
        "tracing::warn!(%error, \"no\");",
        "tracing::warn!(?error, \"no\");",
        "tracing::warn!(cause = %error, \"no\");",
        "warn!(cause = error, \"no\");",
        "tracing::error!(\"no: {error}\");",
        "tracing::error!(\"no: {error:?}\");",
        "tracing::error!(\"no: {}\", error);",
        "tracing::error!(\"no: {}\", error.to_string());",
        "tracing::info!(target: \"x\", a = 1, %error);",
        "log::info!(\"no: {error}\");",
        "event!(Level::INFO, %error);",
        "tracing::event!(Level::INFO, { error.message = %error }, \"no\");",
    ] {
        assert_wrong(text, "error");
    }
}

#[test]
fn a_line_deep_in_the_code_is_found() {
    let text = "let _ = run(|| match end { Err(error) => vec![debug!(%error)], _ => vec![] });";
    assert_wrong(text, "error");
}

#[test]
fn an_unknown_value_is_private() {
    assert_wrong("info!(question, \"asked\");", "question");
    assert_wrong("info!(len = 1, \"asked {}\", turn.text());", "text");
    assert_wrong(
        "info!(\"asked {}\", Some(question).unwrap_or_default());",
        "Some",
    );
}

#[test]
fn the_message_says_what_to_write() {
    let problems = problems(&line("tracing::warn!(%error, \"no\");"));
    for part in [
        "%log_text(&error)",
        "%log_private(&error)",
        "agent_framework_core::telemetry",
        "// Safe in a log: `error` is",
    ] {
        assert!(problems.contains(part), "{problems}");
    }
}

#[test]
fn a_value_that_asks_the_switch_is_right() {
    assert_right("tracing::warn!(error = %log_text(&error), \"no\");");
    assert_right("tracing::warn!(\"no: {}\", self.setup.log_text(&error));");
    assert_right("tracing::warn!(\"no: {}\", telemetry.log_private(&text));");
    assert_right("tracing::warn!(error.type = error_name(&error), \"no\");");
}

#[test]
fn a_fact_is_right() {
    assert_right("info!(tool = tool.name(), items = items.len(), \"done after {elapsed:?}\");");
    assert_right("info!(run_id, is_new, status = %answer.status, ms = time as u64, \"{NAME}\");");
    assert_right("info!(target: TARGET, parent: span, \"no value {{error}}\");");
}

#[test]
fn a_comment_gives_the_reason_for_its_own_words_only() {
    let reason = "// Safe in a log: `left` is a number.\n    ";
    assert_right(&format!("{reason}info!(left, \"a\");"));
    assert_right("info!(\n        // Safe in a log: `left` is a number.\n        left,\n    );");
    let text = format!("fn log() {{\n    {reason}info!(left, %error, \"a\");\n}}");
    let problems = problems(&text);
    assert!(
        problems.contains("part.rs:3: the log line has `error`"),
        "{problems}"
    );
    assert!(!problems.contains("has `left`"), "{problems}");
}

#[test]
fn a_comment_that_is_no_reason_does_not_count() {
    let text = "fn log() {\n    // `error` is here.\n    info!(%error);\n}";
    assert!(problems(text).contains("the log line has `error`"));
    let text =
        "fn log() {\n    // Safe in a log: `error` is a word.\n    run();\n    info!(%error);\n}";
    assert!(problems(text).contains("the log line has `error`"));
}

#[test]
fn a_span_of_an_attribute_must_not_take_the_arguments() {
    for attribute in [
        "#[instrument]",
        "#[tracing::instrument(err)]",
        "#[instrument(skip_all, err)]",
        "#[instrument(skip_all, ret)]",
        "#[instrument(level = \"debug\")]",
    ] {
        let problems = problems(&format!("{attribute}\nfn work(question: &str) {{}}\n"));
        assert!(
            problems.contains("part.rs:1: `#[instrument]`"),
            "{attribute}\n{problems}"
        );
    }
    let problems = problems("#[instrument(skip_all)]\nfn work(question: &str) {}\n");
    assert!(!problems.contains("instrument"), "{problems}");
}

#[test]
fn tests_can_log_what_they_want() {
    let ours = complete();
    ours.write(
        "crates/a/tests/own/main.rs",
        &line("tracing::warn!(%error);"),
    );
    let (_, output, errors) = ours.parity(&["check"]);
    assert!(!format!("{output}{errors}").contains("log line"));
}

#[test]
fn a_value_on_a_span_counts_like_one_in_a_log_line() {
    for text in [
        "let span = tracing::info_span!(\"run\", input = question);",
        "span.record(names::INPUT, question);",
        "self.span.record(names::INPUT, question.as_str());",
        "call.span().record(names::INPUT, question);",
        "Span::current().record(\"input\", &question);",
    ] {
        let problems = problems(&line(text));
        assert!(
            problems.contains("part.rs:2: the span has `question`"),
            "{text}\n{problems}"
        );
        assert_right(&format!(
            "// Safe in a span: `question` is here only with the switch.\n    {text}"
        ));
    }
    assert_right("let span = info_span!(\"run\", agent.id = &*agent.id, input = Empty);");
    assert_right("span.record(names::MAX_TOKENS, i64::from(most));");
    assert_right("let span = info_span!(\"run\", server.port = port.map(i64::from));");
    assert_right("span.record(names::MODEL, \"small\");");
    // This one is no span.
    assert_right("list.record(question);");
}
