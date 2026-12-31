//! The names of both generations.

use agent_framework_durable::names::{AddressVersion, AgentSessionId};
use agent_framework_durable::worker::Tasks;
use agent_framework_durable::{DurableAgent, DurableSession};
use serde_json::json;

use crate::caller::Counter;
use crate::host::Plain;

fn agent(name: &str) -> DurableAgent {
    Plain::say("unused").named(name).durable()
}

fn registered(agent: DurableAgent) -> Vec<String> {
    let mut tasks = Tasks::new();
    agent.register(&mut tasks).unwrap();
    let mut names = tasks.names().entities;
    names.sort();
    names
}

fn refused(agent: DurableAgent) -> String {
    let mut tasks = Tasks::new();
    let error = agent.register(&mut tasks).unwrap_err().to_string();
    assert_eq!(tasks.names().entities.len(), 0);
    error
}

/// The same session after a trip as JSON.
fn restored(session: &DurableSession) -> DurableSession {
    serde_json::from_value(json!(session)).unwrap()
}

fn address(session: &DurableSession) -> AgentSessionId {
    session.address().unwrap().unwrap()
}

#[test]
fn test_phase_one_registers_only_new_names_and_advertises_actual_sdk_filters() {
    let new = || agent("assistant").with_version(AddressVersion::V2);
    assert_eq!(registered(new()), ["dafx-v2-assistant"]);
    let both = ["dafx-assistant", "dafx-v2-assistant"];
    assert_eq!(registered(new().with_old_sessions()), both);
}

#[test]
fn test_two_phase_rejects_unverified_backend_and_invalid_cutover_options() {
    // Old sessions without the new addresses.
    let error = refused(agent("assistant").with_old_sessions());
    assert!(error.contains("second generation"), "{error}");
}

#[test]
fn test_client_new_addresses_and_serialized_old_addresses_are_not_retargeted() {
    let client = Counter::default().client().with_version(AddressVersion::V2);
    let agent = client.agent("assistant").unwrap();
    let new = agent.create_session();
    assert!(address(&new).to_string().starts_with("@dafx-v2-assistant@"));
    assert_eq!(address(&restored(&new)), address(&new));

    let old = DurableSession::at(&AgentSessionId::new("assistant", "original-key"));
    let handle = agent.handle(address(&restored(&old)), "turn-1").unwrap();
    let entity = handle.address().entity().unwrap();
    assert_eq!(entity.to_string(), "@dafx-assistant@original-key");
    let parsed = AgentSessionId::parse("@dafx-assistant@original-key", Some("assistant"), None);
    assert_eq!(parsed.unwrap().entity_name().unwrap(), "dafx-assistant");

    for name in ["dafx-assistant", "dafx-v2-assistant"] {
        let old = DurableSession::at(&AgentSessionId::new(name, "original-key"));
        assert_eq!(address(&restored(&old)), address(&old));
    }
    let error = AgentSessionId::parse("@dafx-v3-assistant@original-key", None, None).unwrap_err();
    assert!(error.to_string().contains("Unsupported"), "{error}");
}

#[test]
fn test_historical_version_looking_names_keep_client_serialization_and_isolated_registration() {
    for name in ["v2-assistant", "V3-customer"] {
        let session = Counter::default()
            .client()
            .agent(name)
            .unwrap()
            .create_session();
        let own = address(&session);
        let entity = format!("dafx-{name}");
        assert_eq!(own.entity_name().unwrap(), entity);
        assert_eq!(address(&restored(&session)), own);
        let parsed = AgentSessionId::parse(&own.to_string(), Some(name), None).unwrap();
        assert_eq!(parsed.entity_name().unwrap(), entity);
        assert_eq!(registered(agent(name)), [entity.to_lowercase()]);
    }
}

#[test]
fn test_two_phase_rejects_names_in_its_actual_generation_two_namespace_before_registration() {
    for has_old in [false, true] {
        let with = |name: &str| {
            let agent = agent(name).with_version(AddressVersion::V2);
            if has_old {
                agent.with_old_sessions()
            } else {
                agent
            }
        };
        for name in ["v2-assistant", "V2-assistant"] {
            let error = refused(with(name));
            assert!(error.contains("namespace"), "{error}");
        }
        let names = registered(with("V3-customer"));
        assert_eq!(names[0], "dafx-v2-v3-customer");
    }
}
