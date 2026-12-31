//! What is on without a change, what the environment says, and what each call leaves alone.

use std::sync::Arc;

use agent_framework_core::telemetry::{Conventions, Enable, Telemetry, TelemetrySink};
use agent_framework_core::{Environment, Settings};
use agent_framework_testkit::Recorder;

const INSTRUMENTATION: &str = "ENABLE_INSTRUMENTATION";
const SENSITIVE: &str = "ENABLE_SENSITIVE_DATA";
const EVENTS: &str = "ENABLE_MESSAGE_EVENTS";
const OPT_IN: &str = "OTEL_SEMCONV_STABILITY_OPT_IN";

fn telemetry(variables: &[(&str, &str)]) -> Telemetry {
    let environment = variables
        .iter()
        .fold(Environment::empty(), |all, (name, value)| {
            all.with(*name, *value)
        });
    Telemetry::new(&Settings::new("").with_environment(environment)).unwrap()
}

/// On, and with private data.
fn state(telemetry: &Telemetry) -> (bool, bool) {
    (telemetry.is_on(), telemetry.is_sensitive())
}

const fn enable(sensitive: Option<bool>, message_events: Option<bool>) -> Enable {
    Enable {
        sensitive,
        message_events,
        force: false,
    }
}

#[test]
fn test_enable_sensitive_telemetry_function() {
    let telemetry = telemetry(&[(INSTRUMENTATION, "false"), (SENSITIVE, "false")]);
    assert_eq!(state(&telemetry), (false, false));
    telemetry.enable(Enable::sensitive());
    assert_eq!(state(&telemetry), (true, true));
}

#[test]
fn test_enable_instrumentation_function() {
    let telemetry = telemetry(&[(INSTRUMENTATION, "false"), (SENSITIVE, "false")]);
    assert!(!telemetry.is_on());
    telemetry.enable(Enable::default());
    assert_eq!(state(&telemetry), (true, false));
}

#[test]
fn test_enable_instrumentation_with_sensitive_data() {
    let telemetry = telemetry(&[(INSTRUMENTATION, "false"), (SENSITIVE, "false")]);
    telemetry.enable(enable(Some(true), None));
    assert_eq!(state(&telemetry), (true, true));
}

#[test]
fn test_enable_instrumentation_explicit_param_overrides_env() {
    let telemetry = telemetry(&[(INSTRUMENTATION, "false"), (SENSITIVE, "true")]);
    telemetry.enable(enable(Some(false), None));
    assert_eq!(state(&telemetry), (true, false));
}

#[test]
fn test_enable_instrumentation_message_events_overrides_env() {
    for events in [false, true] {
        let other = (!events).to_string();
        let telemetry = telemetry(&[
            (EVENTS, &other),
            (SENSITIVE, "false"),
            (INSTRUMENTATION, "false"),
        ]);
        assert_eq!(telemetry.sends_message_events(), !events);
        telemetry.enable(enable(None, Some(events)));
        assert_eq!(state(&telemetry), (true, false));
        assert_eq!(telemetry.sends_message_events(), events);
    }
}

/// Python also sets them with the set-up of the exporters. In Rust the set-up has no such parameter.
#[test]
fn test_enable_instrumentation_preserves_message_events() {
    for events in [false, true] {
        let from_environment = telemetry(&[(EVENTS, &events.to_string())]);
        let from_call = telemetry(&[(EVENTS, &(!events).to_string())]);
        from_call.enable(enable(None, Some(events)));
        for telemetry in [from_environment, from_call] {
            telemetry.enable(Enable::default());
            assert_eq!(telemetry.sends_message_events(), events);
        }
    }
}

#[test]
fn test_enable_instrumentation_message_events_respects_sticky_disable() {
    for now in [false, true] {
        for events in [Some(false), Some(true), None] {
            for force in [false, true] {
                let telemetry = telemetry(&[(EVENTS, &now.to_string())]);
                telemetry.disable();
                telemetry.enable(Enable {
                    sensitive: Some(true),
                    message_events: events,
                    force,
                });
                assert_eq!(state(&telemetry), (force, force));
                assert_eq!(telemetry.is_disabled(), !force);
                let expected = events.filter(|_| force).unwrap_or(now);
                assert_eq!(telemetry.sends_message_events(), expected);
            }
        }
    }
}

/// The part that exports is the sink here.
#[test]
fn test_enable_instrumentation_message_events_preserves_providers() {
    let telemetry = telemetry(&[]);
    let sink: Arc<dyn TelemetrySink> = Arc::new(Recorder::default());
    telemetry.set_sink(Arc::clone(&sink));
    for events in [Some(false), Some(true), None] {
        telemetry.enable(enable(None, events));
        assert!(Arc::ptr_eq(&telemetry.sink(), &sink));
    }
}

#[test]
fn test_observability_settings_defaults_instrumentation_true() {
    assert_eq!(state(&telemetry(&[])), (true, false));
}

#[test]
fn test_enable_instrumentation_reads_env_sensitive_data() {
    let telemetry = telemetry(&[(INSTRUMENTATION, "false"), (SENSITIVE, "true")]);
    telemetry.enable(enable(Some(false), None));
    assert_eq!(state(&telemetry), (true, false));
    telemetry.enable(Enable::default());
    assert_eq!(state(&telemetry), (true, true));
}

#[test]
fn test_enable_message_events_defaults_true() {
    assert!(telemetry(&[]).sends_message_events());
}

#[test]
fn test_enable_message_events_can_be_disabled() {
    assert!(!telemetry(&[(EVENTS, "false")]).sends_message_events());
}

#[test]
fn test_semconv_defaults_to_latest_experimental_when_unset() {
    assert_eq!(telemetry(&[]).conventions(), Conventions::Latest);
}

#[test]
fn test_semconv_explicit_empty_opts_into_baseline() {
    let telemetry = telemetry(&[(OPT_IN, "")]);
    assert_eq!(telemetry.conventions(), Conventions::Baseline);
}

#[test]
fn test_semconv_explicit_token_opts_into_latest_experimental() {
    let telemetry = telemetry(&[(OPT_IN, "gen_ai_latest_experimental")]);
    assert_eq!(telemetry.conventions(), Conventions::Latest);
}

#[test]
fn test_semconv_multi_value_list_checks_for_gen_ai_token() {
    let of = |list| telemetry(&[(OPT_IN, list)]).conventions();
    assert_eq!(
        of("database, gen_ai_latest_experimental"),
        Conventions::Latest
    );
    assert_eq!(of("database,messaging"), Conventions::Baseline);
}

#[test]
fn test_disable_instrumentation_flips_settings_off() {
    let telemetry = telemetry(&[(SENSITIVE, "true")]);
    telemetry.enable(Enable::sensitive());
    assert_eq!(state(&telemetry), (true, true));
    telemetry.disable();
    assert_eq!(state(&telemetry), (false, false));
    assert!(!telemetry.shows_content());
}

#[test]
fn test_disable_instrumentation_is_sticky_against_enable_instrumentation() {
    let telemetry = telemetry(&[]);
    telemetry.disable();
    telemetry.enable(enable(Some(true), None));
    assert_eq!(state(&telemetry), (false, false));
}

#[test]
fn test_disable_instrumentation_is_sticky_against_enable_sensitive_telemetry() {
    let telemetry = telemetry(&[]);
    telemetry.disable();
    telemetry.enable(Enable::sensitive());
    assert_eq!(state(&telemetry), (false, false));
}

#[test]
fn test_enable_instrumentation_force_clears_disable() {
    let telemetry = telemetry(&[]);
    telemetry.disable();
    telemetry.enable(enable(Some(true), None).force());
    assert_eq!(state(&telemetry), (true, true));
}

#[test]
fn test_enable_sensitive_telemetry_force_clears_disable() {
    let telemetry = telemetry(&[]);
    telemetry.disable();
    telemetry.enable(Enable::sensitive().force());
    assert_eq!(state(&telemetry), (true, true));
}

#[test]
fn test_disable_instrumentation_persists_after_force_until_redisabled() {
    let telemetry = telemetry(&[]);
    telemetry.disable();
    telemetry.enable(Enable::default().force());
    assert!(telemetry.is_on());
    telemetry.disable();
    telemetry.enable(Enable::default());
    assert!(!telemetry.is_on());
}
