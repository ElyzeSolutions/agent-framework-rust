//! `DelegatingAIFunctionTests.cs`: a tool around another tool.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{
    ArgumentError, BoxFuture, Tool, ToolBody, ToolContext, ToolError, ToolRunner, ToolSpec,
};
use serde_json::json;

use crate::support::{call, refusal};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct City {
    name: String,
}

fn inner(was_called: &Arc<AtomicBool>) -> Tool {
    let was_called = Arc::clone(was_called);
    let run = move |city: City| {
        was_called.store(true, Ordering::Relaxed);
        async move { format!("Sunny in {}", city.name) }
    };
    Tool::new("TestFunction", "A test function.", run)
        .needs_approval()
        .with_property("owner", "weather")
}

/// It only hands everything on.
struct Around(Arc<dyn ToolBody>);

impl ToolBody for Around {
    fn check(&self, spec: &ToolSpec, arguments: JsonMap) -> Result<JsonMap, ArgumentError> {
        self.0.check(spec, arguments)
    }

    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        self.0.call(arguments, context)
    }
}

/// The model and the program see no difference.
fn has_same_facts(outer: &Tool, inner: &Tool) {
    let (outer, inner) = (outer.spec(), inner.spec());
    assert_eq!(outer.name, inner.name);
    assert_eq!(outer.description, inner.description);
    assert_eq!(outer.parameters, inner.parameters);
    assert_eq!(outer.needs_approval, inner.needs_approval);
    assert_eq!(outer.additional_properties, inner.additional_properties);
}

#[tokio::test]
async fn default_overrides_delegate_to_inner_function() {
    let was_called = Arc::default();
    let inner = inner(&was_called);
    let ToolRunner::Local(body) = inner.runner() else {
        panic!("not a function");
    };
    let around = Around(Arc::clone(body));
    let outer = Tool::from_parts(inner.spec().clone(), ToolRunner::Local(Arc::new(around)));
    has_same_facts(&outer, &inner);
    assert_eq!(call(&outer, json!({"name": "Bern"})).await, "Sunny in Bern");
    assert!(was_called.load(Ordering::Relaxed));
    let (path, rule, _) = refusal(&outer, json!({})).await;
    assert_eq!((&*path, &*rule), ("name", "is required"));
}

#[tokio::test]
async fn overridden_invocation_successfully_invoked() {
    let was_called = Arc::default();
    let inner = inner(&was_called);
    let outer = inner
        .clone()
        .with_function(async |_: JsonMap, _: ToolContext| 84);
    has_same_facts(&outer, &inner);
    assert_eq!(call(&outer, json!({"name": "Bern"})).await, "84");
    assert!(!was_called.load(Ordering::Relaxed));
}
