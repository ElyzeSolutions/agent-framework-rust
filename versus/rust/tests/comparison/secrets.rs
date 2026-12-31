//! Nothing private leaves the program without the switch for it.
//!
//! Each text of a scenario that a person, a model, a tool, a service or an instruction wrote gets a mark. Then the spans, the
//! measurements, the events and the log lines of the whole run must not have it.

use std::io;
use std::sync::{Arc, Mutex};

use agent_framework_testkit::in_another_process;
use serde_json::{Map, Value};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::format::FmtSpan;
use tracing_subscriber::layer::{Layer as _, SubscriberExt as _};
use versus::{ModelServer, Scenario, Script, Store, Telemetry};
use versus_rust::play;

use crate::versus;

const MARK: &str = "QXSECRETXQ";

/// Fields whose text belongs to the program or to the protocol: names, kinds and ids. Everything else is private.
const OPEN: &[&str] = &[
    "approval",
    "auto_approve",
    "call",
    "call_id",
    "container_id",
    "conversation",
    "decision",
    "description",
    "file_id",
    "forged_id",
    "headers",
    "history",
    "id",
    "incomplete",
    "kind",
    "media_type",
    "modes",
    "must_fail",
    "name",
    "parameters",
    "role",
    "server_label",
    "status",
    "stop",
    "strategy",
    "telemetry",
    "tool",
    "type",
    "why",
    // An answer that was recorded from a real service. Its parts must fit together.
    "raw",
];

/// Values that a person, a model or a tool made: here each text is private, whatever its field is called.
const PRIVATE: &[&str] = &["arguments", "changed_arguments", "host_results", "value"];

/// A middleware answers before the agent works, so these runs tell nothing.
const QUIET: &[&str] = &[
    "middleware/agent_answers",
    "middleware/agent_terminates",
    "telemetry/middleware_ends_before_the_run",
];

/// Marks the private texts in the JSON of a scenario.
fn mark(value: &mut Value) {
    match value {
        Value::String(text) => mark_text(text),
        Value::Array(entries) => entries.iter_mut().for_each(mark),
        Value::Object(object) => {
            // The code of an error is one of the service, the one of a hosted tool comes from the model.
            let is_error = object.contains_key("code") && object.contains_key("message");
            for (name, entry) in object.iter_mut() {
                match name.as_str() {
                    "options" => mark_options(entry),
                    "host_results" => mark_host_results(entry),
                    name if PRIVATE.contains(&name) => mark_all(entry),
                    name if name == "code" && is_error => {}
                    // The arguments and the answer of a call are private, its name and its id are not.
                    "call" if entry.is_object() => mark(entry),
                    name if OPEN.contains(&name) => {}
                    _ => mark(entry),
                }
            }
        }
        _ => {}
    }
}

/// Of the options of a request only the data of the caller is private. The others are settings.
fn mark_options(options: &mut Value) {
    if let Some(metadata) = options.get_mut("metadata") {
        mark_all(metadata);
    }
}

fn mark_host_results(results: &mut Value) {
    for result in results.as_array_mut().into_iter().flatten() {
        if let Some(result) = result.get_mut("result") {
            mark_all(result);
        }
    }
}

fn mark_all(value: &mut Value) {
    match value {
        Value::String(text) => mark_text(text),
        // The pieces of a text. A mark in the middle would break them when they are JSON together.
        Value::Array(pieces) if pieces.iter().all(Value::is_string) => {
            let whole: String = pieces.iter().filter_map(Value::as_str).collect();
            if serde_json::from_str::<Map<String, Value>>(&whole).is_err() {
                pieces.iter_mut().for_each(mark_all);
            }
        }
        Value::Array(entries) => entries.iter_mut().for_each(mark_all),
        Value::Object(object) => object.values_mut().for_each(mark_all),
        _ => {}
    }
}

fn mark_text(text: &mut String) {
    // The bytes of a picture would be broken.
    if text.starts_with("data:") || text.starts_with("iVBOR") {
        return;
    }
    if let Ok(mut inside) = serde_json::from_str::<Map<String, Value>>(text) {
        inside.values_mut().for_each(mark_all);
        *text = Value::Object(inside).to_string();
    } else {
        text.push_str(MARK);
    }
}

/// All scenarios with their marks, and with or without the switch.
fn marked(telemetry: Option<Telemetry>) -> Vec<(String, Scenario)> {
    let loaded = Store::new(versus()).scenarios("").unwrap();
    let scenarios = loaded.into_iter().map(|mut loaded| {
        mark(&mut loaded.json);
        let mut scenario: Scenario = serde_json::from_value(loaded.json).unwrap();
        scenario.telemetry = telemetry;
        (loaded.name, scenario)
    });
    scenarios.collect()
}

/// Plays a scenario in all its modes. Gives what the turns told to `OpenTelemetry`.
fn told(name: &str, scenario: &Scenario) -> Vec<Value> {
    let mut told = Vec::new();
    for mode in &scenario.modes {
        let server = ModelServer::start(Script::of(scenario)).unwrap();
        let turns = play(scenario, *mode, &server.url());
        let turns = turns.unwrap_or_else(|error| panic!("{name}: {error}"));
        told.extend(turns.into_iter().filter_map(|turn| turn.telemetry));
    }
    told
}

fn has_mark(text: &str) -> bool {
    text.to_uppercase().contains(MARK)
}

#[test]
fn no_private_text_is_in_the_telemetry_without_the_switch() {
    let mut found = Vec::new();
    for (name, scenario) in marked(Some(Telemetry::Facts)) {
        let told = told(&name, &scenario);
        assert!(!told.is_empty(), "{name} told nothing");
        for turn in told {
            for part in ["spans", "metrics", "events"] {
                collect(&turn[part], &format!("{name} {part}"), &mut found);
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The places with the mark.
fn collect(value: &Value, place: &str, found: &mut Vec<String>) {
    match value {
        Value::String(text) if has_mark(text) => found.push(format!("{place}: {text}")),
        Value::Array(entries) => {
            for entry in entries {
                let name = entry.get("name").and_then(Value::as_str).unwrap_or("[]");
                collect(entry, &format!("{place}.{name}"), found);
            }
        }
        Value::Object(object) => {
            for (name, entry) in object {
                if has_mark(name) {
                    found.push(format!("{place}: {name}"));
                }
                collect(entry, &format!("{place}.{name}"), found);
            }
        }
        _ => {}
    }
}

/// Without this, the test above could look at the wrong place.
#[test]
fn the_switch_shows_the_private_texts() {
    let mut without = Vec::new();
    for (name, scenario) in marked(Some(Telemetry::PrivateData)) {
        let told = Value::from(told(&name, &scenario));
        let mut found = Vec::new();
        collect(&told, &name, &mut found);
        if found.is_empty() {
            without.push(name);
        }
    }
    assert_eq!(without, QUIET);
}

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Lines {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[test]
fn no_private_text_is_in_a_log_line_without_the_switch() {
    // `tracing` keeps for all threads which lines somebody reads. Another test that ends its reader could switch these off.
    let test = "secrets::no_private_text_is_in_a_log_line_without_the_switch";
    if !in_another_process(test, &[]) {
        return;
    }
    let mut found = Vec::new();
    for (name, scenario) in marked(None) {
        let lines = Lines::default();
        let ours = tracing_subscriber::filter::filter_fn(|line| {
            line.target().starts_with("agent_framework")
        });
        let format = tracing_subscriber::fmt::layer()
            .with_writer(lines.clone())
            .with_ansi(false)
            .with_span_events(FmtSpan::CLOSE);
        let subscriber = tracing_subscriber::registry().with(format.with_filter(ours));
        tracing::subscriber::with_default(subscriber, || told(&name, &scenario));
        let bytes = lines.0.lock().unwrap().clone();
        let text = String::from_utf8(bytes).unwrap();
        let is_quiet = !text.contains("invoke_agent");
        assert_eq!(is_quiet, QUIET.contains(&name.as_str()), "{name}");
        let private = text.lines().filter(|line| has_mark(line));
        found.extend(private.map(|line| format!("{name}: {line}")));
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}
