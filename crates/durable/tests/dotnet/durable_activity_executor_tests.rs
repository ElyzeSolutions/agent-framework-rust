//! What a step takes: a value with a type that its executor handles, and nothing else.

use std::collections::BTreeMap;

use agent_framework_durable::worker::Fault;
use agent_framework_workflows::{Context, DataType, DataValue, Executor, WorkflowData};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::bench::{Bench, Notes, single};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Record {
    id: String,
    amount: f64,
}

impl WorkflowData for Record {
    fn data_type() -> DataType {
        DataType::named("Record")
    }
}

/// A type with its own way to read JSON.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Loud(String);

impl<'de> Deserialize<'de> for Loud {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        String::deserialize(reader).map(|text| Self(text.to_uppercase()))
    }
}

impl WorkflowData for Loud {
    fn data_type() -> DataType {
        DataType::named("Loud")
    }
}

fn record(id: &str, amount: f64) -> Record {
    Record {
        id: id.to_owned(),
        amount,
    }
}

/// An executor for this type that notes what it gets as JSON.
struct Probe {
    bench: Bench,
    notes: Notes,
    step: (String, Value),
}

impl Probe {
    /// `first` is an input of a client that the executor takes. It is only there to get the form of a step.
    async fn new<T: WorkflowData>(first: Value) -> Self {
        let notes = Notes::default();
        let kept = notes.clone();
        let mut bench = Bench::new(move || {
            let notes = kept.clone();
            let run = move |data: T, ctx: Context<(), String>| {
                notes.add(json!(data).to_string());
                ctx.output("handled".to_owned());
                async { Ok(()) }
            };
            single("probe", &Executor::function("input", run).unwrap())
        });
        let turn = bench.start("probe", "root", first).await;
        let step = turn.only();
        let step = (step.name().to_owned(), step.input().clone());
        Self { bench, notes, step }
    }

    async fn send(&self, input: Value) -> Result<Value, Fault> {
        self.bench.activity(&self.step.0, input).await
    }

    /// Runs the step with this message.
    async fn run(&self, data: Value) -> Result<Value, Fault> {
        let mut input = self.step.1.clone();
        input["delivery"]["message"]["data"] = data;
        self.send(input).await
    }

    /// Checks that the executor got exactly this.
    async fn takes(&self, data: Value, expected: Value) {
        let before = self.notes.all().len();
        let result = self.run(data).await.unwrap();
        assert_eq!(result["events"][0]["data"]["value"], "handled");
        assert_eq!(self.notes.all()[before..], [expected.to_string()]);
    }

    /// Checks that the executor did not run.
    async fn refuses(&self, data: Value) {
        let shown = data.to_string();
        self.refused(&self.run(data).await, &shown);
    }

    fn refused(&self, result: &Result<Value, Fault>, shown: &str) {
        assert!(matches!(result, Err(Fault::Failed(_))), "{shown}");
        assert_eq!(self.notes.all(), [""; 0], "{shown}");
    }
}

fn wire(data: impl WorkflowData) -> Value {
    serde_json::to_value(DataValue::new(data)).unwrap()
}

async fn records() -> Probe {
    Probe::new::<Record>(json!({"id": "first", "amount": 1.0})).await
}

async fn lists() -> Probe {
    Probe::new::<Vec<Record>>(json!([{"id": "first", "amount": 1.0}])).await
}

#[tokio::test]
async fn deserialize_input_string_type_returns_input_as_is() {
    let probe = Probe::new::<String>(json!("first")).await;
    let data = json!({"type": "string", "value": "hello world"});
    probe.takes(data, json!("hello world")).await;
}

#[tokio::test]
async fn deserialize_input_simple_object_deserializes_correctly() {
    let one = record("EXP-001", 100.5);
    records().await.takes(wire(one.clone()), json!(one)).await;
}

#[tokio::test]
async fn deserialize_input_string_array_deserializes_directly() {
    let probe = Probe::new::<Vec<String>>(json!(["first"])).await;
    let list = ["a", "b", "c"].map(str::to_owned).to_vec();
    probe.takes(wire(list.clone()), json!(list)).await;
}

#[tokio::test]
async fn deserialize_input_typed_array_from_fan_in_deserializes_each_element() {
    let list = vec![record("EXP-001", 100.0), record("EXP-002", 200.0)];
    lists().await.takes(wire(list.clone()), json!(list)).await;
}

#[tokio::test]
async fn deserialize_input_typed_array_with_single_element_deserializes_correctly() {
    let list = vec![record("EXP-001", 50.0)];
    lists().await.takes(wire(list.clone()), json!(list)).await;
}

#[tokio::test]
async fn deserialize_input_typed_array_with_null_element_throws_invalid_operation_exception() {
    let mut data = wire(vec![record("EXP-001", 50.0)]);
    data["value"] = json!([null]);
    lists().await.refuses(data).await;
}

#[tokio::test]
async fn deserialize_input_invalid_json_throws_json_exception() {
    let mut data = wire(record("EXP-001", 50.0));
    data["value"] = json!("not valid json");
    records().await.refuses(data).await;
}

#[tokio::test]
async fn execute_async_unsupported_resolved_type_rejects_before_activation_async() {
    let probe = records().await;
    let map = BTreeMap::from([("a".to_owned(), Loud("b".to_owned()))]);
    for data in [
        wire(Loud("a".to_owned())),
        wire(vec![Loud("a".to_owned())]),
        wire(map),
        wire("text".to_owned()),
        wire(1_i64),
    ] {
        probe.refuses(data.clone()).await;
        let mut broken = data;
        broken["value"] = json!("not JSON");
        probe.refuses(broken).await;
    }
}

#[tokio::test]
async fn execute_async_supported_element_does_not_authorize_container_async() {
    let probe = records().await;
    let one = record("a", 1.0);
    probe.refuses(wire(vec![one.clone()])).await;
    let map = BTreeMap::from([("a".to_owned(), one)]);
    probe.refuses(wire(map)).await;
}

#[tokio::test]
async fn execute_async_invalid_explicit_name_rejects_before_payload_parsing_async() {
    let probe = records().await;
    let names = [
        "",
        " ",
        "\t\r\n",
        " Record",
        "Record ",
        "record",
        "Record[[",
        "Record[",
        "Record, Missing",
        "Missing.Input",
        "integer,",
    ];
    for name in names {
        for value in [json!("not JSON"), json!({"id": "a", "amount": 1.0})] {
            probe.refuses(json!({"type": name, "value": value})).await;
        }
    }
}

#[tokio::test]
async fn execute_async_malformed_named_envelope_does_not_become_legacy_input_async() {
    let probe = records().await;
    let value = json!({"id": "a", "amount": 1.0});
    for data in [
        Value::Null,
        json!(42),
        json!("Record"),
        json!([]),
        json!({}),
        json!({"value": value}),
        json!({"type": 42, "value": value}),
        json!({"type": [], "value": value}),
        json!({"type": true, "value": value}),
        json!({"type": null, "value": value}),
        json!({"Type": "Record", "value": value}),
    ] {
        probe.refuses(data).await;
    }
    // The same for the input around the message.
    let good = &probe.step.1;
    for (name, wrong) in [
        ("state", json!(42)),
        ("memory", json!("text")),
        ("place", json!({})),
        ("delivery", Value::Null),
    ] {
        let mut input = good.clone();
        input[name] = wrong;
        probe.refused(&probe.send(input).await, name);
    }
    for input in [Value::Null, json!("text"), json!({"input": "text"})] {
        let shown = input.to_string();
        probe.refused(&probe.send(input).await, &shown);
    }
}

#[tokio::test]
async fn execute_async_named_envelope_requires_input_async() {
    let probe = records().await;
    probe.refuses(json!({"type": "Record"})).await;
    probe
        .refuses(json!({"type": "Record", "value": null}))
        .await;
}

#[tokio::test]
async fn execute_async_supported_fan_in_array_materializes_registered_elements_async() {
    let probe = Probe::new::<Vec<Loud>>(json!(["first"])).await;
    let mut data = wire(vec![Loud(String::new())]);
    data["value"] = json!(["one", "two"]);
    probe.takes(data, json!(["ONE", "TWO"])).await;
}

#[tokio::test]
async fn execute_async_supported_closed_generic_materializes_registered_elements_async() {
    let probe = Probe::new::<BTreeMap<String, Record>>(json!({})).await;
    let map = BTreeMap::from([
        ("one".to_owned(), record("a", 1.0)),
        ("two".to_owned(), record("b", 2.0)),
    ]);
    probe.takes(wire(map.clone()), json!(map)).await;
}

#[tokio::test]
async fn execute_async_supported_converter_invokes_converter_and_handler_async() {
    let probe = Probe::new::<Loud>(json!("first")).await;
    let data = json!({"type": "Loud", "value": "quiet"});
    probe.takes(data, json!("QUIET")).await;
}

#[tokio::test]
async fn execute_async_supported_string_keeps_exact_payload_async() {
    let probe = Probe::new::<String>(json!("first")).await;
    for text in [
        r#"["{\"value\":42}","not JSON"]"#,
        r#"{"type":"integer","value":1}"#,
        " \t ",
        "",
    ] {
        probe.takes(wire(text.to_owned()), json!(text)).await;
    }
}

#[tokio::test]
async fn execute_async_supported_string_array_keeps_exact_elements_async() {
    let probe = Probe::new::<Vec<String>>(json!(["first"])).await;
    let list = ["{}", "not JSON", "null"].map(str::to_owned).to_vec();
    probe.takes(wire(list.clone()), json!(list)).await;
}
