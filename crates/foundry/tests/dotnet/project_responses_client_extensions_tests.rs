//! `ProjectResponsesClientExtensionsTests.cs`: a conversation that the service does not keep.

use serde_json::json;

use crate::foundry::body_of;
use crate::requests::{hello, open};

#[test]
fn as_i_chat_client_with_stored_output_disabled_preserves_existing_raw_representation_factory() {
    let sources = "web_search_call.action.sources";
    let encrypted = "reasoning.encrypted_content";
    for include in [json!([sources]), json!([sources, encrypted, "other"])] {
        let options = open(json!({"include": include.clone(), "store": false}));
        let body = body_of(&hello(options)).unwrap();
        assert_eq!(body["store"], false);
        assert_eq!(body["include"], include);
    }
}
