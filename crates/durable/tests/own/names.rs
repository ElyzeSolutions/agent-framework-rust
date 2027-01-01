use agent_framework_durable::names::{
    answer_event_name, check_instance_id, message_id, parse_message_id, public_request_id,
    qualify_request_id, split_request_id,
};
use agent_framework_durable::{AddressVersion, AgentSessionId, DurableSession};
use serde_json::json;

#[test]
fn an_unknown_generation_in_an_address_is_an_error() {
    for text in ["@dafx-v3-a@k", "@dafx-v99999999999999999999999-a@k"] {
        let error = AgentSessionId::parse(text, None, None).unwrap_err();
        assert!(error.to_string().contains("address version"), "{error}");
    }
    let old = AgentSessionId::parse("@dafx-v2-a@k", None, Some(AddressVersion::V1)).unwrap();
    assert_eq!(
        old.name, "dafx-v2-a",
        "the first generation takes a name as it is"
    );
    let error = AgentSessionId::parse("@dafx-v1-a@k", None, Some(AddressVersion::V2)).unwrap_err();
    assert!(error.to_string().contains("does not match"), "{error}");
}

#[test]
fn an_error_does_not_show_the_key() {
    let error = AgentSessionId::parse("private-key", None, None).unwrap_err();
    assert!(!format!("{error} {error:?}").contains("private-key"));
}

#[test]
fn a_saved_session_keeps_its_generation() {
    let address = AgentSessionId::new("a", "k").with_version(AddressVersion::V2);
    let saved = json!(DurableSession::at(&address));
    assert_eq!(saved["durable_entity_version"], 2);
    let restored: DurableSession = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(restored.address().unwrap(), Some(address));

    for wrong in [
        json!(3),
        json!(0),
        json!(true),
        json!("2"),
        json!(null),
        json!(2.0),
    ] {
        let mut saved = saved.clone();
        saved["durable_entity_version"] = wrong;
        let error = serde_json::from_value::<DurableSession>(saved).unwrap_err();
        assert!(
            error.to_string().contains("durable_entity_version"),
            "{error}"
        );
    }
}

#[test]
fn the_instance_id_of_a_program_is_checked_and_not_changed() {
    for id in [
        "r",
        "Case sensitive",
        "a::b",
        "~._-",
        " root ",
        &"r".repeat(100),
    ] {
        check_instance_id(id).unwrap();
    }
    for id in [
        "",
        " ",
        "@reserved",
        "非ASCII",
        "a\n",
        "a\u{7f}",
        &"r".repeat(101),
    ] {
        assert!(check_instance_id(id).is_err(), "{id:?}");
    }
}

#[test]
fn a_message_id_gives_back_its_place() {
    for executor in ["input", "writer_2", "世界"] {
        assert_eq!(
            parse_message_id(&message_id(executor, 12)),
            Some((executor, 12))
        );
    }
    for other in ["", "wf_a", "wf__1", "wf_a_", "wf_a_x", "msg_a_1"] {
        assert_eq!(parse_message_id(other), None, "{other}");
    }
}

/// The scheduler refuses other letters than these, and more than 100 of them.
#[test]
fn each_request_has_an_event_name_that_the_scheduler_takes() {
    let plain = ["call_1", "a-b.c:d+e", &"x".repeat(100)];
    for id in plain {
        assert_eq!(answer_event_name(id), id);
    }
    let long = "x".repeat(101);
    let other = [
        "call#2",
        "turn/content",
        "send?",
        "a b",
        "é",
        "a~0~b",
        &*long,
    ];
    let names = other.map(answer_event_name);
    for name in &names {
        assert!(name.starts_with("dafxrq_v1_") && name.len() == 74, "{name}");
        assert_eq!(answer_event_name(name), *name);
    }
    let different: std::collections::HashSet<&String> = names.iter().collect();
    assert_eq!(different.len(), other.len());
}

/// An id of a program cannot look like the address of another question.
#[test]
fn each_request_has_an_address_of_its_own() {
    for id in ["approve", "auto::0", "turn/content", "é", &"x".repeat(100)] {
        assert_eq!(public_request_id(id), id);
    }
    let made = answer_event_name("turn/content");
    let (long, doubled) = ("x".repeat(101), "~".repeat(51));
    let ids = [
        "sub~0~approve",
        "sub~~0~~approve",
        "~",
        "~~",
        "~0~approve",
        "sub~0",
        "approve",
        &*made,
        &*made.to_uppercase(),
        "dafxrq_v1_",
        &*long,
        &*public_request_id(&long),
        &*doubled,
    ];
    let mut addresses = Vec::new();
    for id in ids {
        let own = public_request_id(id);
        assert_eq!(split_request_id(&own), None, "{id}");
        let below = qualify_request_id("sub", 0, &own);
        let hop = split_request_id(&below).unwrap();
        assert_eq!((hop.executor, hop.ordinal, hop.request), ("sub", 0, &*own));
        assert!(own.len() <= 1024, "{id}");
        addresses.extend([own, below]);
    }
    let count = addresses.len();
    let events: std::collections::HashSet<String> = addresses
        .iter()
        .map(|address| answer_event_name(address).to_lowercase())
        .collect();
    assert_eq!(events.len(), count);
}

/// A refused agent must not take a name, or it gets the sessions of another one.
#[test]
fn a_refused_agent_leaves_no_name() {
    use std::sync::Arc;

    use agent_framework_durable::{DurableAgent, Tasks};
    use agent_framework_testkit::ActingAgent;

    let agent = |version| {
        let agent = DurableAgent::named("orders", Arc::new(ActingAgent::saying("ok"))).unwrap();
        agent.with_version(version)
    };
    for first in [AddressVersion::V1, AddressVersion::V2] {
        let mut tasks = Tasks::new();
        agent(first).register(&mut tasks).unwrap();
        let before = tasks.names();
        let both = agent(AddressVersion::V2).with_old_sessions();
        both.register(&mut tasks).unwrap_err();
        assert_eq!(tasks.names(), before);
        let other = match first {
            AddressVersion::V1 => AddressVersion::V2,
            _ => AddressVersion::V1,
        };
        agent(other).register(&mut tasks).unwrap();
        assert_eq!(tasks.names().entities.len(), 2);
    }
}
