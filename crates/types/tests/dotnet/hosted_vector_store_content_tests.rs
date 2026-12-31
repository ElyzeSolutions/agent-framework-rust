//! `Contents/HostedVectorStoreContentTests.cs`

use agent_framework_types::Content;
use serde_json::json;

use crate::support::is_content;

#[test]
fn json_deserialization_known_payload() {
    let saved = json!({"type": "hosted_vector_store", "vector_store_id": "vs-abc123"});
    is_content(Content::hosted_vector_store("vs-abc123"), saved);
}
