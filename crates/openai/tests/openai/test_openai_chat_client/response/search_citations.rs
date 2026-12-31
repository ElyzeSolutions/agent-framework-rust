//! Citations of a search index. The address or the title of the document comes in another part of the answer.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, Annotation, ChatResponse, ChatResponseUpdate, Result,
};
use agent_framework_openai::response::{AnswerHook, RawJson};
use serde_json::{Value, json};

use crate::answers::{contents, context, done, stream, stream_with, update};
use crate::logs::logs_of;

const ADDRESS: &str =
    "https://example.search.windows.net/indexes/my-index/docs/doc-123?api-version=2024-07-01";

fn citation(title: &str) -> Value {
    citation_with(json!({"title": title, "url": "https://example.search.windows.net/"}))
}

fn citation_with(fields: Value) -> Value {
    let mut annotation = json!({"type": "url_citation", "start_index": 100, "end_index": 112});
    crate::answers::set(&mut annotation, fields);
    json!({
        "type": "response.output_text.annotation.added",
        "annotation_index": 0,
        "annotation": annotation,
    })
}

/// The service gives the output as a text with JSON.
fn search(output: &str) -> Value {
    done(&json!({"type": "azure_ai_search_call_output", "output": output}))
}

fn found(addresses: &[&str]) -> Value {
    search(&json!({"get_urls": addresses}).to_string())
}

fn annotation(answer: &ChatResponse) -> &Annotation {
    let contents = answer.messages.iter().flat_map(|it| &it.contents);
    let mut annotations = contents.flat_map(|it| it.annotations.iter().flatten());
    annotations.next().unwrap()
}

/// The address of the first citation of the answer.
fn address(events: &[Value]) -> Option<String> {
    let read = stream(events);
    let props = &annotation(read.answer()).0["additional_properties"];
    props.get("get_url").map(|url| url.as_str().unwrap().into())
}

#[test]
fn test_streaming_azure_ai_search_output_enriches_final_url_citation_get_url() {
    let output = json!({"documents": [{"id": "doc-123"}], "get_urls": [ADDRESS]});
    let events = [citation("doc_0"), search(&output.to_string())];
    assert_eq!(stream(&events).updates[1].contents, []);
    assert_eq!(address(&events).as_deref(), Some(ADDRESS));
}

/// Python changes the updates again after the reader has them. Here the answer of the agent comes from the final answer.
#[test]
fn test_streaming_azure_ai_search_output_enriches_mapped_agent_response() {
    let read = stream(&[citation("doc_0"), found(&[ADDRESS])]);
    let answer: AgentResponse = read.end.unwrap().into();
    let annotations = answer.messages[0].contents[0].annotations.as_deref();
    let annotation = &annotations.unwrap()[0];
    assert_eq!(annotation.0["additional_properties"]["get_url"], ADDRESS);
}

#[test]
fn test_streaming_azure_ai_search_output_does_not_overwrite_existing_get_url() {
    let existing =
        "https://example.search.windows.net/indexes/my-index/docs/existing?api-version=2024-07-01";
    let events = [
        citation_with(json!({
            "title": "doc_0",
            "url": "https://example.search.windows.net/",
            "get_url": existing,
        })),
        found(&["https://example.search.windows.net/indexes/my-index/docs/replacement"]),
    ];
    assert_eq!(address(&events).as_deref(), Some(existing));
}

#[test]
fn test_streaming_azure_ai_search_output_uses_global_doc_index_across_search_events() {
    let third = "https://example.search.windows.net/docs/three";
    let events = [
        citation("doc_2"),
        found(&["https://example.search.windows.net/docs/one"]),
        found(&["https://example.search.windows.net/docs/two", third]),
    ];
    assert_eq!(address(&events).as_deref(), Some(third));
}

/// Changes the properties of each citation before the answer is complete.
#[derive(Debug)]
struct Properties(Option<Value>);

impl AnswerHook for Properties {
    fn update(&self, _: &RawJson, update: &mut ChatResponseUpdate) -> Result<()> {
        let contents = update.contents.iter_mut();
        for annotation in contents.flat_map(|it| it.annotations.iter_mut().flatten()) {
            annotation.0.remove("additional_properties");
            if let Some(props) = &self.0 {
                annotation
                    .0
                    .insert("additional_properties".into(), props.clone());
            }
        }
        Ok(())
    }
}

#[test]
fn test_streaming_azure_ai_search_output_normalizes_non_dict_additional_properties() {
    let mut context = context();
    context.hook = Some(Arc::new(Properties(Some(json!(null)))));
    let read = stream_with(&[citation("doc_0"), found(&[ADDRESS])], context);
    assert_eq!(
        annotation(read.answer()).0["additional_properties"],
        json!({"get_url": ADDRESS})
    );
}

#[test]
fn test_streaming_azure_ai_search_output_does_not_create_additional_properties_for_unusable_citation()
 {
    let mut context = context();
    context.hook = Some(Arc::new(Properties(None)));
    let read = stream_with(&[citation("source_0"), found(&[ADDRESS])], context);
    let annotation = annotation(read.answer());
    assert_eq!(annotation.title(), Some("source_0"));
    assert!(!annotation.0.contains_key("additional_properties"));
}

#[test]
fn test_streaming_azure_ai_search_output_ignores_unusable_get_url_data() {
    let one = json!({"get_urls": [ADDRESS]}).to_string();
    for (title, output) in [
        ("doc_2", one.as_str()),
        ("source_0", one.as_str()),
        ("doc_0", r#"{"documents": [{"id": "doc-0"}]}"#),
        ("doc_0", "{not-json"),
    ] {
        assert_eq!(address(&[citation(title), search(output)]), None);
    }
}

/// An event only for the output of a search.
fn dedicated() -> Value {
    json!({
        "type": "response.azure_ai_search_call_output.done",
        "output": json!({"get_urls": [ADDRESS]}).to_string(),
    })
}

#[test]
fn test_extract_azure_ai_search_get_urls_accepts_dedicated_output_event() {
    let events = [citation("doc_0"), dedicated()];
    assert_eq!(address(&events).as_deref(), Some(ADDRESS));
}

#[test]
fn test_parse_chunk_from_openai_ignores_dedicated_azure_ai_search_events() {
    let (update, lines) = logs_of(|| update(dedicated()));
    assert_eq!(update.contents, []);
    assert_eq!(lines, [""; 0]);
}

const DOCUMENT: &str = "inspection_procedures_p1_c0";

fn mcp_output() -> String {
    format!(
        r#"
Retrieved 1 document.

【4:1†source】
{{
  "id": "{DOCUMENT}",
  "content": "Inspection Procedures content",
  "title": "Inspection Procedures",
  "source": "inspection_procedures.pdf"
}}
"#
    )
}

fn check_document(annotation: &Annotation) {
    let props = &annotation.0["additional_properties"];
    assert_eq!(props["mcp_document_id"], DOCUMENT);
    assert_eq!(props["document_title"], "Inspection Procedures");
    assert_eq!(props["source"], "inspection_procedures.pdf");
}

#[test]
fn test_streaming_mcp_searchindex_citation_enriched_from_mcp_output() {
    let address = format!("mcp://searchindex/{DOCUMENT}");
    let read = stream(&[
        done(&json!({"type": "mcp_call", "id": "mcp_test", "output": mcp_output()})),
        citation_with(json!({"title": address, "url": address})),
    ]);
    check_document(annotation(read.answer()));
}

#[test]
fn test_parse_response_enriches_mcp_searchindex_citation_from_mcp_output() {
    let address = format!("mcp://searchindex/{DOCUMENT}");
    let contents = contents(json!([
        {
            "type": "mcp_call",
            "id": "mcp_123",
            "call_id": null,
            "name": "knowledge_base_retrieve",
            "server_label": "knowledge-base",
            "arguments": r#"{"queries":["ticket policy"]}"#,
            "output": mcp_output(),
        },
        {
            "type": "message",
            "content": [{
                "type": "output_text",
                "text": "All tickets must be acknowledged within 1 hour.【14:1†source】",
                "annotations": [{
                    "type": "url_citation",
                    "title": address,
                    "url": address,
                    "start_index": 221,
                    "end_index": 233,
                }],
                "logprobs": null,
            }],
        },
    ]));
    let annotations = contents.last().unwrap().annotations.as_deref();
    check_document(&annotations.unwrap()[0]);
}
