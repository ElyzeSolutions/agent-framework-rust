//! What makes the middleware.

use agent_framework_agent_hooks::sdk::{AgentContextBuilder, EnforcementMode, InterceptionEmitter};
use agent_framework_agent_hooks::{AgentHooks, DeclaredHooks, HostSession};
use agent_framework_core::telemetry::{feature_token, features};
use agent_framework_core::{AgentExt, Environment, Settings};
use agent_framework_testkit::FakeClient;

use super::declarations::{binding, document};
use crate::guards::{Allow, PLAIN_RUN, Records, deny};
use crate::runs::{agent, play};

/// Python resets its marks first and compares the whole token. The marks here are for the whole process, and other tests run at the
/// same time, so this looks at the one bit.
#[test]
fn test_agent_hooks_factories_activate_feature_telemetry() {
    let makers: [fn(); 3] = [
        || drop(AgentHooks::new().interceptor(Allow::default()).middleware()),
        || {
            let hooks = DeclaredHooks::new(document([binding("allow")]));
            drop(hooks.interceptor("allow", Allow::default()).middleware());
        },
        || {
            let mut emitter = InterceptionEmitter::new(EnforcementMode::Enforce, None);
            emitter.register(Box::new(Allow::default()));
            let builder = AgentContextBuilder::new("a", "agent-framework", "s");
            drop(HostSession::new(emitter, builder).middleware());
        },
    ];
    for make in makers {
        make();
        let settings = Settings::new("").with_environment(Environment::empty());
        let token = feature_token(&settings).unwrap();
        let marks = u128::from_str_radix(token.strip_prefix("v1.").unwrap(), 16).unwrap();
        assert_ne!(marks & (1 << features::AGENT_HOOKS), 0);
    }
}

#[test]
fn test_factory_requires_interceptors() {
    let error = AgentHooks::new().middleware().err().unwrap();
    assert!(error.message().contains("at least one interceptor"));
}

#[tokio::test]
async fn test_bundle_at_construction_is_fully_enforced() {
    let records = Records::default();
    let hooks = AgentHooks::new().interceptor(deny("output", "egress_blocked"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    assert_eq!(
        play(agent.run("hello"), false).await.reason(),
        "egress_blocked"
    );
    assert_eq!(records.points(), PLAIN_RUN);
}

#[test]
fn test_factory_returns_an_indivisible_bundle() {
    let set = AgentHooks::new().interceptor(Allow::default()).middleware();
    let set = set.unwrap();
    // The three parts are values of one set. What happens when only one of them is installed is in `sessions`.
    assert_eq!((set.agent.len(), set.chat.len(), set.tool.len()), (1, 1, 1));
}
