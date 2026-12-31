//! The providers that search before a run. A test looks at the requests and at what the run gets.

mod test_agentic_search;
mod test_auto_discover_vector_field;
mod test_before_run_agentic;
mod test_before_run_filtering;
mod test_before_run_semantic;
mod test_client_construction;
mod test_ensure_knowledge_base;
mod test_extract_document_text;
mod test_find_vector_fields;
mod test_find_vectorizable_fields;
mod test_init_agentic_validation;
mod test_init_credential_resolution;
mod test_init_semantic;
mod test_parse_messages_from_kb_response;
mod test_parse_references_to_annotations;
mod test_prepare_messages_for_kb_search;
mod test_preview_feature_gating;
mod test_semantic_search;

use agent_framework_core::telemetry::FreshProcess;

use crate::support::context::{documents, run_with, semantic};

#[tokio::test]
async fn test_before_run_marks_azure_ai_search_used() {
    let process = FreshProcess::start();
    let provider = semantic(&documents(Vec::new())).build().unwrap();
    assert_eq!(process.token(), None);
    assert_eq!(run_with(&provider, Vec::new()).await.unwrap().len(), 0);
    // The bit 65 alone.
    assert_eq!(process.token().as_deref(), Some("v1.20000000000000000"));
}
