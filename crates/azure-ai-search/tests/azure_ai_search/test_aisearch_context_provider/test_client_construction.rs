//! The provider uses the version of its connection. Without a choice that is the stable one of the crate.

use agent_framework_types::Message;
use agent_framework_vectors::testing::FakeService;
use serde_json::json;

use crate::support::context::{
    AGENTIC, agentic, agentic_preview, documents, knowledge_service, run_with, semantic,
};

fn versions(service: &FakeService) -> Vec<String> {
    let seen = service.seen();
    let versions = seen.iter().map(|seen| seen.param("api-version").unwrap());
    versions.map(str::to_owned).collect()
}

#[tokio::test]
async fn test_search_client_built_without_api_version() {
    let service = documents(Vec::new());
    let provider = semantic(&service).build().unwrap();
    run_with(&provider, vec![Message::user("question")])
        .await
        .unwrap();
    assert_eq!(versions(&service), ["2026-04-01"; 2]);
}

#[tokio::test]
async fn test_index_client_built_without_api_version_agentic() {
    let service = knowledge_service(&[], json!({}));
    for (provider, version) in [
        (agentic(&service), "2026-04-01"),
        (agentic_preview(&service), AGENTIC),
    ] {
        service.forget();
        let provider = provider.build().unwrap();
        run_with(&provider, vec![Message::user("question")])
            .await
            .unwrap();
        assert_eq!(versions(&service), [version; 2]);
    }
}
