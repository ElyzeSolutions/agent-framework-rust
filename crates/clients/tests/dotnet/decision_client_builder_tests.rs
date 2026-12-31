use std::sync::{Arc, Mutex};

use agent_framework_clients::{DecisionClientBuilder, DecisionLayers as _};
use agent_framework_core::decision::{
    DecisionClient, DecisionClientInfo, DecisionOptions, DecisionRequest, DecisionResponse,
};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ToolContext};
use agent_framework_telemetry::LoggedDecisionClient;
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::decisions::{Category, Service, Ticket, definition, ticket};

type Order = Arc<Mutex<Vec<&'static str>>>;

/// A layer that says when it sees a request.
struct Named {
    name: &'static str,
    next: Arc<dyn DecisionClient>,
    order: Order,
}

impl DecisionClient for Named {
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        self.order.lock().unwrap().push(self.name);
        self.next.decide(request, options)
    }

    fn info(&self) -> DecisionClientInfo {
        self.next.info()
    }
}

#[tokio::test]
async fn builds_pipeline_in_order_added() {
    let order = Order::default();
    let layer = |name| {
        let order = Arc::clone(&order);
        move |next| Named { name, next, order }
    };
    let client = DecisionClientBuilder::new(Service::of_ticket())
        .wrap(layer("First"))
        .wrap(layer("Second"))
        .wrap(layer("Third"))
        .build();
    let request = definition().request();
    let answer = client.decide(&request, &DecisionOptions::new()).await;
    answer.unwrap();
    assert_eq!(*order.lock().unwrap(), ["First", "Second", "Third"]);
}

#[tokio::test]
async fn typed_extensions_work_over_built_pipeline() {
    let logs = Logs::start();
    let service = Arc::new(Service::of_ticket());
    let client = Arc::clone(&service)
        .layers()
        .wrap(LoggedDecisionClient::new)
        .configure(|options| {
            options.model.get_or_insert("default-model".to_owned());
        })
        .build();
    let definition = definition();

    let request = definition.request().state(ticket("I was charged twice."));
    let options = DecisionOptions::new();
    let decision = definition
        .decide(&client, &request.unwrap(), &options)
        .await;
    let value = decision.unwrap().value;
    assert_eq!(value.category, Category::Technical);
    assert_eq!(value.refund_request_probability, 0.25);

    let tool = definition.into_tool::<Ticket>("decide", "Decides.", client, options);
    let arguments = json!({"state": {"message": "Please refund me."}});
    let Value::Object(arguments) = arguments else {
        panic!("no object")
    };
    let output = tool.invoke(arguments, ToolContext::default()).await;
    let output = output.unwrap();
    let text = output[0].as_text().unwrap();
    let output: Value = serde_json::from_str(text).unwrap();
    assert_eq!(output["category"], "Technical");

    let seen = service.seen();
    let models = seen.iter().map(|(_, options)| options.model.as_deref());
    assert_eq!(models.collect::<Vec<_>>(), [Some("default-model"); 2]);
    let lines = logs.texts();
    let own = lines.iter().filter(|line| line.contains("decision"));
    assert_eq!(own.count(), 4, "{lines:?}");
}
