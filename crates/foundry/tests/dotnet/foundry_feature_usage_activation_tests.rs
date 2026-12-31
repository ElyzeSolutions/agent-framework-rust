//! `FoundryFeatureUsageActivationTests.cs`: when a feature counts as used.

use agent_framework_core::{ChatClient as _, ChatOptions};
use agent_framework_foundry::FoundryChatClient;
use futures_util::StreamExt as _;

use crate::foundry::{own, own_mask};
use crate::requests::{Service, hello, run};

#[test]
fn constructors_and_factories_do_not_mark_features() {
    let mask = own_mask();
    let project = own(&Service::new()).usage(mask).build().unwrap();
    let client = FoundryChatClient::builder().model("m").project(project);
    client.build().unwrap();
    assert_eq!(mask.token(), None);
}

#[test]
fn foundry_chat_client_streaming_marks_at_enumeration_async() {
    let mask = own_mask();
    let project = own(&Service::new()).usage(mask).build().unwrap();
    let client = FoundryChatClient::builder().model("m").project(project);
    let client = client.build().unwrap();
    run(async {
        let mut stream = client.respond(hello(ChatOptions::default()));
        assert_eq!(mask.token(), None);
        // The body is no stream of events. Only the way of the request counts here.
        let _ = stream.next().await;
    });
    assert_eq!(mask.token().as_deref(), Some("v1.1000000000000"));
}
