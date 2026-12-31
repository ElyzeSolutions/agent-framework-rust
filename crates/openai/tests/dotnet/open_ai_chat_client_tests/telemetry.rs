use agent_framework_core::telemetry::names;
use agent_framework_core::{ChatClient as _, ChatOptions, Delivery};
use agent_framework_telemetry::ObservedClient;
use agent_framework_testkit::Recorder;
use http::StatusCode;
use serde_json::json;

use crate::completions::{choice, client_of, completion, events};
use crate::requests::{Service, hello, run};

#[test]
fn open_ai_api_type_tag_set_to_chat_completions() {
    for delivery in [Delivery::Whole, Delivery::Streamed] {
        let recording = Recorder::start();
        let service = match delivery {
            Delivery::Streamed => {
                let last = json!({"delta": {"content": "Hello!"}, "finish_reason": "stop"});
                Service::with_text(StatusCode::OK, events(&[choice(last)]))
            }
            Delivery::Whole => {
                let message = json!({"role": "assistant", "content": "Hello!"});
                Service::with(StatusCode::OK, &completion(message))
            }
        };
        let client = ObservedClient::new(client_of(&service));
        let mut request = hello(ChatOptions::default()).with_delivery(delivery);
        let telemetry = recording.telemetry(&[]).unwrap();
        request.call.values = request.call.values.with(telemetry);
        run(client.respond(request).finish()).unwrap();

        let span = recording.span("chat test-model");
        let api = span.get(names::OPENAI_API_TYPE);
        assert_eq!(api.as_deref(), Some("chat_completions"));
    }
}
