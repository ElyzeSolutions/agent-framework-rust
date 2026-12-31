use agent_framework_core::telemetry::names;
use agent_framework_core::{ChatClient as _, ChatOptions, Delivery};
use agent_framework_telemetry::ObservedClient;
use agent_framework_testkit::Recorder;
use http::StatusCode;
use serde_json::json;

use crate::requests::{Service, client_of, hello, run};

const EVENTS: &str = "event: response.completed\ndata: {\"type\":\"response.completed\",\"sequence_number\":0,\
    \"response\":{\"id\":\"resp_test\",\"object\":\"response\",\"created_at\":0,\"model\":\"test-model\",\
    \"status\":\"completed\",\"output\":[]}}\n\n";

#[test]
fn open_ai_api_type_tag_set_to_responses() {
    for delivery in [Delivery::Whole, Delivery::Streamed] {
        let recording = Recorder::start();
        let service = match delivery {
            Delivery::Streamed => Service::with(StatusCode::OK, &json!(EVENTS)),
            Delivery::Whole => Service::new(),
        };
        let client = ObservedClient::new(client_of(&service));
        let mut request = hello(ChatOptions::default()).with_delivery(delivery);
        let telemetry = recording.telemetry(&[]).unwrap();
        request.call.values = request.call.values.with(telemetry);
        run(client.respond(request).finish()).unwrap();

        let span = recording.span("chat test-model");
        let api = span.get(names::OPENAI_API_TYPE);
        assert_eq!(api.as_deref(), Some("responses"));
    }
}
