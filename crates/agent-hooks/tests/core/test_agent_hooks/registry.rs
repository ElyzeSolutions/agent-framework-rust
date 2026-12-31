//! What the program registers for a document.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent_hooks::DeclaredHooks;
use agent_framework_agent_hooks::sdk::declaration::{
    BindingContext, DeclarationErrorClass, RegistryError, ToolSeamPosture,
};
use agent_framework_agent_hooks::sdk::{
    AgentContext, ApprovalOutcome, ApprovalRequest, ApprovalResolution, ApprovalResolver,
    DeclarationBuilder, HostDeclaration, HostRegistry, Interceptor, Verdict,
};
use agent_framework_core::AgentExt;
use agent_framework_testkit::{FakeClient, say};
use async_trait::async_trait;
use serde_json::{Value, json};

use super::declarations::{VERSION, binding, document, raw, refusal};
use super::sessions::ApproveAll;
use crate::guards::{Allow, FULL_TOOL_RUN, PLAIN_RUN, Records, deny, guard, points};
use crate::runs::{Weather, agent, asks_weather, play, weather_agent};

/// Registers the kind `acme.allow`.
fn acme(registry: HostRegistry) -> Result<HostRegistry, RegistryError> {
    registry.kind(
        "acme.allow",
        Box::new(|_, _| Ok(Box::new(Allow::default()))),
    )
}

fn acme_binding(id: &str) -> Value {
    json!({"id": id, "kind": "acme.allow"})
}

/// The names of the hooks in each record.
fn all_have_names(records: &Records, expected: &[&str]) {
    let records = records.all();
    assert_ne!(records.len(), 0);
    for record in records {
        let names = record.verdicts.iter();
        let names: Vec<_> = names.filter_map(|one| one.name.as_deref()).collect();
        assert_eq!(names, expected);
    }
}

#[tokio::test]
async fn test_declaration_interceptor_kind_binds_by_name_or_binding_id() {
    let records = Records::default();
    let mut second = binding("second");
    second["config"] = json!({"name": "shared"});
    let hooks = DeclaredHooks::new(document([binding("first"), second]));
    let hooks = hooks.interceptor("first", Allow::default());
    let hooks = hooks.interceptor("shared", Allow::default());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    play(agent.run("hello"), false).await.end.unwrap();
    all_have_names(&records, &["first", "second"]);
}

#[test]
fn test_declaration_interceptor_kind_refuses_bad_config() {
    let configs = [
        json!({"name": "missing"}),
        json!({"name": 3}),
        json!({"other": 1}),
        json!(["allow"]),
    ];
    for config in configs {
        let mut broken = binding("guard");
        broken["config"] = config;
        let hooks = DeclaredHooks::new(document([broken]));
        let hooks = hooks.interceptor("allow", Allow::default());
        let error = hooks.middleware().err().unwrap();
        let refused = refusal(&error);
        assert_eq!(refused.class, DeclarationErrorClass::BindingRejected);
        assert_eq!(refused.findings[0].pointer, "/bindings/0");
        // The text names the binding, and never what its config says.
        assert!(error.message().contains("guard"));
        assert!(!error.message().contains("missing"));
    }
}

#[tokio::test]
async fn test_declaration_lambda_callback_registers_a_kind() {
    let (records, client) = (Records::default(), FakeClient::default());
    let hooks =
        DeclaredHooks::new(document([acme_binding("allow")])).configure_registry(|registry| {
            registry.kind(
                "acme.allow",
                Box::new(|_, _| Ok(Box::new(Allow::default()))),
            )
        });
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&client, hooks);
    play(agent.run("hello"), false).await.end.unwrap();
    assert_eq!(client.calls(), 1);
    assert_eq!(records.points(), PLAIN_RUN);
    for record in records.all() {
        assert_eq!(record.verdict, Verdict::allow());
        assert_eq!(record.interceptors_registered, 1);
    }
}

fn needs_approval() -> impl Interceptor + 'static {
    guard("pre_tool_call", |_| {
        Verdict::escalate(Some("needs_approval".to_owned()), None)
    })
}

/// A run with one tool call that somebody must allow. `approval` is the setting in the document.
async fn approved(
    approval: Value,
    configure: impl FnOnce(HostRegistry) -> Result<HostRegistry, RegistryError> + Send + 'static,
) {
    let (records, weather) = (Records::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let mut value = raw([binding("guard")]);
    value["configuration"]["approval"] = approval;
    let hooks = DeclaredHooks::new(HostDeclaration::from_value(value).unwrap());
    let hooks = hooks.interceptor("guard", needs_approval());
    let hooks = hooks.configure_registry(configure);
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), ["Seattle"]);
    let mut lifted = records.all();
    lifted.retain(|record| record.resolved_by == Some("approval"));
    assert_eq!(points(&lifted), ["pre_tool_call"]);
}

#[tokio::test]
async fn test_declaration_approval_resolver_is_resolved_by_reference() {
    approved(json!({"resolver": "approve-all"}), |registry| {
        registry.approval_resolver("approve-all", Box::new(ApproveAll))
    })
    .await;
}

#[tokio::test]
async fn test_declaration_approval_redactor_is_resolved_by_reference() {
    /// Remembers what it was asked.
    #[derive(Clone, Default)]
    struct Remembers(Arc<Mutex<Vec<Value>>>);
    #[async_trait]
    impl ApprovalResolver for Remembers {
        async fn resolve(&self, request: ApprovalRequest<'_>) -> ApprovalResolution {
            let arguments = request.context["tool_call"]["args"].clone();
            self.0.lock().unwrap().push(arguments);
            ApprovalResolution {
                outcome: ApprovalOutcome::Approve,
                context_identity: request.context_identity,
                verdict: Some(Verdict::allow()),
            }
        }
    }
    let asked = Remembers::default();
    let copy = asked.clone();
    let settings = json!({"resolver": "approve-all", "redactor": "no-args"});
    approved(settings, move |registry| {
        let registry = registry.approval_resolver("approve-all", Box::new(copy))?;
        registry.approval_redactor("no-args", |event: &AgentContext| {
            let mut event = event.clone();
            event["tool_call"]["args"] = json!({});
            event
        })
    })
    .await;
    assert_eq!(*asked.0.lock().unwrap(), [json!({})]);
}

#[tokio::test]
async fn test_declaration_host_registered_kind_receives_the_binding_context() {
    let (records, seen) = (Records::default(), Arc::new(Mutex::new(0)));
    let copy = Arc::clone(&seen);
    let resolve = move |config: &Value, binding: &BindingContext<'_>| {
        *copy.lock().unwrap() += 1;
        assert_eq!((binding.id, binding.kind), ("egress", "acme.guard"));
        assert_eq!(binding.timeout, Some(Duration::from_millis(1500)));
        assert_eq!(binding.declaration_version, VERSION);
        let points: HashSet<_> = binding.at.iter().map(|point| point.as_str()).collect();
        assert_eq!(points, HashSet::from(FULL_TOOL_RUN));
        assert_eq!(
            *config,
            json!({"point": "output", "reason": "egress_blocked"})
        );
        Ok(Box::new(deny("output", "egress_blocked")) as Box<dyn Interceptor>)
    };
    let egress = json!({
        "id": "egress",
        "kind": "acme.guard",
        "config": {"point": "output", "reason": "egress_blocked"},
        "timeout_ms": 1500,
    });
    let hooks = DeclaredHooks::new(document([egress]));
    let hooks = hooks.configure_registry(|registry| registry.kind("acme.guard", Box::new(resolve)));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    assert_eq!(
        play(agent.run("hello"), false).await.reason(),
        "egress_blocked"
    );
    assert_eq!(records.points(), PLAIN_RUN);
    // One time when the middleware is made, so a mistake shows early, and one time for the run.
    assert_eq!(*seen.lock().unwrap(), 2);
}

#[tokio::test]
async fn test_declaration_configure_registry_kind_and_identity_provider_are_honoured() {
    let records = Records::default();
    let mut value = raw([acme_binding("allow")]);
    value["configuration"]["identity_provider"] = json!("acme-id");
    let hooks = DeclaredHooks::new(HostDeclaration::from_value(value).unwrap());
    let hooks = hooks.configure_registry(|registry| {
        assert_eq!(
            registry.surface().tool_seam_host_error,
            ToolSeamPosture::Terminate
        );
        assert!(!registry.surface().streams_unbuffered);
        let registry = acme(registry)?;
        assert_eq!(registry.names().kinds.len(), 1);
        registry.identity_provider("acme-id", |_| "fixed-identity".to_owned())
    });
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    play(agent.run("hello"), false).await.end.unwrap();
    assert_eq!(records.points(), PLAIN_RUN);
    all_have_names(&records, &["allow"]);
    for record in records.all() {
        assert_eq!(record.identity_provider.as_deref(), Some("acme-id"));
        assert_eq!(record.input_identity.as_deref(), Some("fixed-identity"));
    }
}

#[tokio::test]
async fn test_declaration_callback_registering_the_framework_kind_with_interceptors_is_rejected() {
    fn own(registry: HostRegistry) -> Result<HostRegistry, RegistryError> {
        let kind = "agent_framework.interceptor";
        registry.kind(kind, Box::new(|_, _| Ok(Box::new(Allow::default()))))
    }
    let document = document([binding("allow")]);
    let with = |hooks: DeclaredHooks| hooks.interceptor("allow", Allow::default());
    let both = with(DeclaredHooks::new(document.clone())).configure_registry(own);
    let error = both.middleware().err().unwrap();
    assert!(error.message().contains("registered twice"), "{error}");
    // It is a mistake of the program, and not of the document.
    assert!(error.downcast_ref::<RegistryError>().is_some());

    let hooks = with(DeclaredHooks::new(document.clone()))
        .middleware()
        .unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    play(agent.run("hello"), false).await.end.unwrap();
    let alone = DeclaredHooks::new(document).configure_registry(own);
    assert!(alone.middleware().is_ok());
}

#[tokio::test]
async fn test_declaration_configure_registry_is_reusable_after_a_refused_document() {
    for with_interceptors in [false, true] {
        let (records, guard) = (Records::default(), Allow::default());
        let hooks = |bindings: Vec<Value>| {
            let hooks = DeclaredHooks::new(document(bindings)).configure_registry(acme);
            if with_interceptors {
                hooks.interceptor("allow", guard.clone())
            } else {
                hooks
            }
        };
        let unknown = json!({"id": "guard", "kind": "acme.unknown"});
        let error = hooks(vec![unknown]).middleware().err().unwrap();
        assert_eq!(refusal(&error).class, DeclarationErrorClass::KindUnknown);

        let mut bindings = vec![acme_binding("acme")];
        bindings.extend(with_interceptors.then(|| binding("allow")));
        let hooks = hooks(bindings).record_sink(records.sink());
        let agent = agent(&FakeClient::default(), hooks.middleware().unwrap());
        play(agent.run("hello"), false).await.end.unwrap();
        assert_eq!(records.points(), PLAIN_RUN);
        let names: &[_] = if with_interceptors {
            &["acme", "allow"]
        } else {
            &["acme"]
        };
        all_have_names(&records, names);
        assert_eq!(guard.at("input").len(), usize::from(with_interceptors));
    }
}

#[tokio::test]
async fn test_declaration_configure_registry_is_reusable_after_the_callback_raised() {
    let (records, calls) = (Records::default(), Arc::new(Mutex::new(0)));
    let hooks = || {
        let calls = Arc::clone(&calls);
        let hooks = DeclaredHooks::new(document([acme_binding("acme"), binding("allow")]));
        let hooks = hooks.interceptor("allow", Allow::default());
        hooks.configure_registry(move |registry| {
            *calls.lock().unwrap() += 1;
            if *calls.lock().unwrap() == 1 {
                let detail = "host setup failed".to_owned();
                return Err(RegistryError { detail });
            }
            acme(registry)
        })
    };
    let error = hooks().middleware().err().unwrap();
    assert!(error.message().contains("host setup failed"), "{error}");
    let hooks = hooks().record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    play(agent.run("hello"), false).await.end.unwrap();
    all_have_names(&records, &["acme", "allow"]);
    assert_eq!(*calls.lock().unwrap(), 2);
}

#[tokio::test]
async fn test_declaration_two_factories_share_a_callback_and_interceptors() {
    let guard = Allow::default();
    let agents = [(); 2].map(|()| {
        let records = Records::default();
        let hooks = DeclaredHooks::new(document([acme_binding("acme"), binding("allow")]));
        let hooks = hooks.shared_interceptor("allow", Arc::new(guard.clone()));
        let hooks = hooks.configure_registry(acme).record_sink(records.sink());
        (
            agent(&FakeClient::default(), hooks.middleware().unwrap()),
            records,
        )
    });
    for (number, text) in [(0, "one"), (1, "two"), (0, "three")] {
        let answer = play(agents[number].0.run(text), false).await;
        let answer = answer.end.unwrap().text();
        assert_eq!(answer, format!("test response - {text}"));
    }
    let sessions = |records: &Records| {
        let records = records.all().into_iter();
        records
            .map(|record| record.session_id)
            .collect::<HashSet<_>>()
    };
    let [(_, first), (_, second)] = &agents;
    assert_eq!(first.points(), [PLAIN_RUN, PLAIN_RUN].concat());
    assert_eq!(second.points(), PLAIN_RUN);
    assert_eq!((sessions(first).len(), sessions(second).len()), (2, 1));
    assert!(sessions(first).is_disjoint(&sessions(second)));
    all_have_names(first, &["acme", "allow"]);
    all_have_names(second, &["acme", "allow"]);
    let inputs = guard.at("input");
    let inputs: Vec<_> = inputs.iter().map(|one| &one["input"]["content"]).collect();
    assert_eq!(inputs, ["one", "two", "three"]);
}

#[test]
fn test_declaration_factory_accepts_a_built_host_declaration() {
    let built = DeclarationBuilder::default().tool_seam_host_error(ToolSeamPosture::Terminate);
    let built = built.bind(
        "allow",
        "agent_framework.interceptor",
        json!({}),
        None,
        None,
    );
    let hooks = DeclaredHooks::new(built.build().unwrap());
    let hooks = hooks.interceptor("allow", Allow::default());
    assert!(hooks.middleware().is_ok());
}
