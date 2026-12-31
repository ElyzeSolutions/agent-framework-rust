use agent_framework_clients::RoutingContext;
use agent_framework_core::{ChatOptions, Delivery};

use crate::support::request;

#[test]
fn routing_context_carries_request_inputs() {
    let options = ChatOptions {
        model: Some("initial".to_owned()),
        ..ChatOptions::default()
    };
    let original = request("initial", options, Delivery::Whole);
    let mut context = RoutingContext::new(original.clone());
    let texts: Vec<_> = context.request.messages.visible().collect();
    assert_eq!(texts[0].text(), "initial");
    assert_eq!(context.request.options.model.as_deref(), Some("initial"));

    context.request.options.model = Some("changed".to_owned());
    assert_eq!(original.options.model.as_deref(), Some("initial"));
}
