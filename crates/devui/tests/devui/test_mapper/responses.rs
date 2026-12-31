//! The life of a response, and the whole response at its end.

use agent_framework_core::types::Content;
use agent_framework_devui::map::Mapper;
use serde_json::json;

use super::{mapper, output_text, update};
use crate::helpers::output;
use crate::site::types;

#[test]
fn test_agent_lifecycle_events() {
    let mut mapper = mapper();
    let events = mapper.start();
    assert_eq!(types(&events), ["response.created", "response.in_progress"]);
    assert_eq!(events[0]["response"]["model"], "devui");
    assert_eq!(events[0]["response"]["status"], "in_progress");
    mapper.fail("Test error");
    let last = mapper.finish();
    assert_eq!(last["type"], "response.failed");
    assert_eq!(last["response"]["status"], "failed");
    assert_eq!(last["response"]["error"]["message"], "Test error");
}

#[test]
fn test_response_id_is_stable_across_lifecycle_and_aggregation() {
    let id = "resp_tracking_123";
    let mut mapper = Mapper::new(Some(id), None);
    for event in mapper.start() {
        assert_eq!(event["response"]["id"], id);
    }
    assert_eq!(mapper.fail("failed")["response"]["id"], id);
    let response = mapper.response();
    assert_eq!(response["id"], id);
    assert_eq!(response["status"], "failed");
    assert_eq!(response["output"], json!([]));
}

#[test]
fn test_failed_response_retains_partial_output() {
    let mut mapper = mapper();
    update(&mut mapper, vec![Content::text("Partial output")]);
    mapper.fail("failed after output");
    let response = mapper.response();
    assert_eq!(response["status"], "failed");
    assert_eq!(response["error"]["message"], "failed after output");
    assert_eq!(output_text(&response), "Partial output");
}

#[test]
fn test_failed_response_retains_populated_message_output_item() {
    let mut mapper = mapper();
    let text = "Partial workflow output";
    mapper.workflow(&output("final_executor", text.to_owned()), None);
    mapper.fail("failed after workflow output");
    let response = mapper.response();
    assert_eq!(response["status"], "failed");
    assert_eq!(response["error"]["message"], "failed after workflow output");
    assert_eq!(output_text(&response), text);
}

#[test]
fn test_aggregation_preserves_delta_and_complete_message_order() {
    let mut mapper = mapper();
    let first = update(&mut mapper, vec![Content::text("First")]);
    let second = mapper.workflow(&output("final_executor", "Second".to_owned()), None);
    let response = mapper.response();
    assert_eq!(output_text(&response), "FirstSecond");
    assert_eq!(response["output"].as_array().unwrap().len(), 2);
    assert_eq!(response["output"][0]["id"], first[0]["item"]["id"]);
    assert_eq!(response["output"][1]["id"], second[0]["item"]["id"]);
}
