use agent_framework_clients::ChatLayers as _;
use agent_framework_core::{ChatClient as _, ChatOptions, StopToken};
use agent_framework_testkit::{FakeClient, Reply, say};

use crate::support::{WAYS, part, read, request};

#[tokio::test]
async fn configure_options_returned_instance_passed_to_next_client() {
    for model in [None, Some("test".to_owned())] {
        for delivery in WAYS {
            let expected = [part("0"), part("1"), part("2")];
            let inner = FakeClient::new([Reply::Both(expected.to_vec(), say("012"))]);
            let provided = model.clone();
            let client = inner.clone().layers().configure(move |options| {
                assert_eq!(options.model, provided);
                options.model = Some("configured".to_owned());
            });
            let client = client.build();

            let options = ChatOptions {
                model: model.clone(),
                ..ChatOptions::default()
            };
            let mut request = request("hi", options, delivery);
            let stop = StopToken::new();
            request.call.stop = stop.clone();
            let (updates, response) = read(client.respond(request.clone())).await;

            assert_eq!(response.unwrap(), say("012"));
            let count = if delivery == WAYS[0] { 0 } else { 3 };
            assert_eq!(updates, expected[..count]);
            let seen = inner.requests().remove(0);
            assert_eq!(seen.options.model.as_deref(), Some("configured"));
            assert_eq!(request.options.model, model);
            stop.stop("test");
            assert!(seen.call.stop.is_stopped());
        }
    }
}
