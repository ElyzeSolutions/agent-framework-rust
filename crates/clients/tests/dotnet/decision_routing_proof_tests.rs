//! A decision chooses the model of a chat.

use std::sync::Arc;

use agent_framework_clients::{DecisionDefinition, RoutingClient, router_fn};
use agent_framework_core::decision::{
    DecisionAnswer, DecisionForm, DecisionOptions, DecisionRequest, DecisionResponse,
};
use agent_framework_core::types::{ChatResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, ClientInfo, Delivery};
use agent_framework_testkit::{FakeClient, in_time, say};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::decisions::Service;
use crate::support::shared;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
enum Route {
    Fast,
    Reasoning,
}

#[derive(Deserialize, JsonSchema)]
struct Routing {
    route: Route,
}

/// A service that chooses this candidate.
fn choosing(selected: &'static str) -> Service {
    Service::new(move |request: &DecisionRequest| {
        let question = &request.questions()[0];
        let DecisionForm::Choice { candidates } = &question.form else {
            panic!("{question:?}")
        };
        assert_eq!(candidates.len(), 2);
        let answer = DecisionAnswer::choice(&question.id, selected, [(selected, 0.9)])?;
        Ok(DecisionResponse::new(vec![answer]))
    })
}

/// Two models, and a decision before each request.
struct Setup {
    service: Arc<Service>,
    fast: FakeClient,
    reasoning: FakeClient,
}

impl Setup {
    fn new(service: Service) -> Self {
        Self {
            service: Arc::new(service),
            fast: FakeClient::new([say("fast response")]),
            reasoning: FakeClient::new([say("reasoning response")]),
        }
    }

    async fn ask(&self, options: ChatOptions, delivery: Delivery) -> Result<ChatResponse> {
        let definition = DecisionDefinition::<Routing>::builder().choice("route");
        let definition = definition.build().unwrap();
        let service = Arc::clone(&self.service);
        let (fast, reasoning) = (shared(&self.fast), shared(&self.reasoning));
        let router = router_fn(move |context| {
            let (definition, service) = (definition.clone(), Arc::clone(&service));
            let (fast, reasoning) = (Arc::clone(&fast), Arc::clone(&reasoning));
            Box::pin(async move {
                let texts = context.request.messages.visible().map(Message::text);
                let texts: Vec<String> = texts.collect();
                let request = definition.request().state(texts)?;
                let options = DecisionOptions::new();
                let decision = definition.decide(&service, &request, &options).await?;
                let (client, model) = match decision.value.route {
                    Route::Fast => (fast, "fast-model"),
                    Route::Reasoning => (reasoning, "reasoning-model"),
                };
                context.request.options.model = Some(model.to_owned());
                Ok(client)
            })
        });
        let client = RoutingClient::new(router, ClientInfo::default());
        let messages = vec![Message::user("Compare the two designs.")];
        let request = ChatRequest::new(messages, options).with_delivery(delivery);
        in_time(client.respond(request).finish()).await
    }

    fn calls(&self) -> [usize; 3] {
        let service = self.service.seen().len();
        [
            service,
            self.fast.requests().len(),
            self.reasoning.requests().len(),
        ]
    }
}

#[tokio::test]
async fn consumer_owned_typed_decision_selector_selects_configured_client_and_preserves_request() {
    let cases = [
        ("Fast", "fast-model", "fast response", [1, 1, 0]),
        (
            "Reasoning",
            "reasoning-model",
            "reasoning response",
            [1, 0, 1],
        ),
    ];
    for (route, model, text, calls) in cases {
        let setup = Setup::new(choosing(route));
        let options = ChatOptions {
            model: Some("caller-model".to_owned()),
            temperature: Some(0.2),
            ..ChatOptions::default()
        };
        let response = setup.ask(options, Delivery::Whole).await.unwrap();
        assert_eq!(response.text(), text);
        assert_eq!(setup.calls(), calls);
        let mut requests = setup.fast.requests();
        requests.extend(setup.reasoning.requests());
        let forwarded = &requests[0];
        assert_eq!(forwarded.options.model.as_deref(), Some(model));
        assert_eq!(forwarded.options.temperature, Some(0.2));
        let texts: Vec<_> = forwarded.messages.visible().map(Message::text).collect();
        assert_eq!(texts, ["Compare the two designs."]);
    }
}

#[tokio::test]
async fn consumer_owned_typed_decision_selector_forwards_streaming_response() {
    let setup = Setup::new(choosing("Reasoning"));
    let response = setup.ask(ChatOptions::default(), Delivery::Streamed).await;
    assert_eq!(response.unwrap().text(), "reasoning response");
    assert_eq!(setup.calls(), [1, 0, 1]);
}

/// Here the type of the program knows all routes. A route without a client is a candidate that nobody asked for.
#[tokio::test]
async fn consumer_owned_typed_decision_selector_requires_configured_candidate() {
    let setup = Setup::new(choosing("unconfigured"));
    let response = setup.ask(ChatOptions::default(), Delivery::Whole).await;
    let error = response.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert_eq!(setup.calls(), [1, 0, 0]);
}

#[tokio::test]
async fn consumer_owned_typed_decision_selector_propagates_decision_failure_before_chat() {
    let failed = Service::new(|_| Err(Error::new(ErrorKind::TimedOut, "route provider failed")));
    let wrong = Service::new(|_| {
        let answer = DecisionAnswer::choice("wrong-route-question", "Fast", [("Fast", 0.9)])?;
        Ok(DecisionResponse::new(vec![answer]))
    });
    let kinds = [ErrorKind::TimedOut, ErrorKind::IntegrationInvalidResponse];
    for (service, kind) in [failed, wrong].into_iter().zip(kinds) {
        let setup = Setup::new(service);
        let response = setup.ask(ChatOptions::default(), Delivery::Whole).await;
        assert_eq!(response.unwrap_err().kind(), kind);
        assert_eq!(setup.calls(), [1, 0, 0]);
    }
}

#[tokio::test]
async fn consumer_owned_typed_decision_selector_propagates_cancellation_before_chat() {
    let stopped = |_: &DecisionRequest| Err(Error::new(ErrorKind::Cancelled, "stopped"));
    let setup = Setup::new(Service::new(stopped));
    let response = setup.ask(ChatOptions::default(), Delivery::Whole).await;
    assert_eq!(response.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(setup.calls(), [1, 0, 0]);
}
