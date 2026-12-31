use std::sync::Arc;

use agent_framework_clients::DecisionLayers as _;
use agent_framework_core::decision::{DecisionClient as _, DecisionOptions};

use crate::decisions::{Service, definition};

#[tokio::test]
async fn configure_options_returned_instance_passed_to_next_client() {
    let request = definition().request();
    for model in [None, Some("test".to_owned())] {
        let service = Arc::new(Service::of_ticket());
        let expected = model.clone();
        let client = Arc::clone(&service)
            .layers()
            .configure(move |options| {
                assert_eq!(options.model, expected);
                options.model = Some("changed".to_owned());
            })
            .build();
        let mut options = DecisionOptions::new();
        options.model.clone_from(&model);
        client.decide(&request, &options).await.unwrap();
        // The options of the caller stay as they are.
        assert_eq!(options.model, model);
        let seen = service.seen();
        assert_eq!(seen[0].0, request);
        assert_eq!(seen[0].1.model.as_deref(), Some("changed"));
    }
}
