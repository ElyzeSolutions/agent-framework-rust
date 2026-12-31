//! Python: `devui/tests/devui/test_mapper.py`.

mod contents;
mod executors;
mod responses;
mod workflows;

use agent_framework_core::types::Content;
use agent_framework_devui::map::Mapper;
use agent_framework_testkit::agent_update;
use serde_json::Value;

/// The events of one update with these contents.
fn update(mapper: &mut Mapper, contents: Vec<Content>) -> Vec<Value> {
    mapper.update(&agent_update(Some("test_msg"), contents))
}

fn mapper() -> Mapper {
    Mapper::new(None, None)
}

/// A text with which a model refuses.
fn refusal(text: &str) -> Content {
    Content::text(text).with_property("model_output_kind", "refusal")
}

/// The texts of all messages of a response, one after the other.
fn output_text(response: &Value) -> String {
    let items = response["output"].as_array().unwrap().iter();
    let parts = items.flat_map(|item| item["content"].as_array().unwrap());
    parts.filter_map(|part| part["text"].as_str()).collect()
}
