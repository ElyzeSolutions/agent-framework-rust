use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_clients::{RoutingClient, ScoreAggregation, SemanticRouter};
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ChatClient as _, ChatOptions, ClientInfo, Delivery};
use agent_framework_testkit::{FakeClient, in_time, say};

use crate::support::{Closing, Shared, request};

/// Knows the vector of each text of a test.
#[derive(Clone)]
struct Vectors {
    known: &'static [(&'static str, [f32; 2])],
    /// How many calls had more than one text.
    batches: Arc<AtomicUsize>,
}

impl Vectors {
    fn new(known: &'static [(&'static str, [f32; 2])]) -> Self {
        Self {
            known,
            batches: Arc::default(),
        }
    }
}

impl EmbeddingClient for Vectors {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        if inputs.len() > 1 {
            self.batches.fetch_add(1, Ordering::SeqCst);
        }
        let vector = |input: &Content| {
            let mut known = self.known.iter();
            let known = known.find(|(text, _)| input.as_text() == Some(text));
            known.expect("the test knows each text").1
        };
        Box::pin(std::future::ready(Ok(inputs.iter().map(vector).collect())))
    }
}

/// A model that always says the same.
fn says(text: &str) -> Shared {
    Arc::new(FakeClient::new(vec![say(text); 5]))
}

async fn ask(router: SemanticRouter, question: &str) -> [String; 2] {
    let client = RoutingClient::new(router, ClientInfo::default());
    let ask = || {
        let request = request(question, ChatOptions::default(), Delivery::Whole);
        in_time(client.respond(request).finish())
    };
    [ask().await.unwrap().text(), ask().await.unwrap().text()]
}

#[test]
fn semantic_routing_rejects_invalid_configuration() {
    let client = says("");
    let start = || SemanticRouter::builder(Vectors::new(&[]), Arc::clone(&client));
    let profile = || start().client(Arc::clone(&client), ["profile"]);
    let wrong = [
        start(),
        start().client(Arc::clone(&client), [""; 0]),
        start().client(Arc::clone(&client), [" "]),
        profile().threshold(1.1),
        profile().threshold(f64::NAN),
        profile().top(0),
        profile()
            .threshold(2.1)
            .top(2)
            .aggregation(ScoreAggregation::Sum),
    ];
    for builder in wrong {
        let error = builder.build().err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    assert!(profile().build().is_ok());
}

#[tokio::test]
async fn semantic_routing_selects_best_profile_and_caches_index() {
    let vectors = Vectors::new(&[
        ("code profile", [1.0, 0.0]),
        ("writing profile", [0.0, 1.0]),
        ("debug this code", [1.0, 0.0]),
    ]);
    let (code, writing) = (says("code"), says("writing"));
    let router = SemanticRouter::builder(vectors.clone(), Arc::clone(&writing))
        .client(code, ["code profile"])
        .client(writing, ["writing profile"])
        .leave_open()
        .build()
        .unwrap();
    assert_eq!(ask(router, "debug this code").await, ["code", "code"]);
    assert_eq!(vectors.batches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn semantic_routing_aggregates_global_top_k_by_client() {
    for (aggregation, threshold, expected) in [
        (ScoreAggregation::Mean, 0.3, "code"),
        (ScoreAggregation::Sum, 1.5, "writing"),
    ] {
        let vectors = Vectors::new(&[
            ("code", [1.0, 0.0]),
            ("writing one", [0.8, 0.6]),
            ("writing two", [0.8, -0.6]),
            ("query", [1.0, 0.0]),
        ]);
        let code = says("code");
        let router = SemanticRouter::builder(vectors, Arc::clone(&code))
            .client(code, ["code"])
            .client(says("writing"), ["writing one", "writing two"])
            .threshold(threshold)
            .top(3)
            .aggregation(aggregation)
            .build()
            .unwrap();
        assert_eq!(ask(router, "query").await[0], expected);
    }
}

#[tokio::test]
async fn semantic_routing_uses_default_below_threshold() {
    let vectors = Vectors::new(&[
        ("code profile", [1.0, 0.0]),
        ("unrelated query", [0.0, 1.0]),
    ]);
    let router = SemanticRouter::builder(vectors, says("default"))
        .client(says("profiled"), ["code profile"])
        .threshold(0.5)
        .build()
        .unwrap();
    assert_eq!(ask(router, "unrelated query").await[0], "default");
}

/// The client of the vectors has no `close`: it ends when the router is dropped.
#[tokio::test]
async fn semantic_routing_disposes_owned_resources_once() {
    let (profiled, default) = (Closing::default(), Closing::default());
    let shared: Shared = Arc::new(profiled.clone());
    let router = SemanticRouter::builder(Vectors::new(&[]), Arc::new(default.clone()))
        .client(Arc::clone(&shared), ["profile"])
        .client(shared, ["another profile"])
        .build()
        .unwrap();
    let client = RoutingClient::new(router, ClientInfo::default());
    client.close().await.unwrap();
    assert_eq!([profiled.closed(), default.closed()], [1, 1]);
}
