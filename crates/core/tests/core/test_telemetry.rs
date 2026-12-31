//! `test_telemetry.py`: the name of the framework in the requests, and the token of the used features.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use agent_framework_core::telemetry::{
    FEATURE_LIST_VERSION, FEATURE_MASK_DISABLED, FeatureMask, FreshProcess, PRODUCT,
    USER_AGENT_DISABLED, UserAgent, add_user_agent_prefix, feature_token, features,
    mark_feature_used, with_token, without_token,
};
use agent_framework_core::{Environment, Settings};
use http::{HeaderMap, HeaderName, HeaderValue};

/// The number of an agent in the public list.
const AGENT: u8 = 0;

fn settings(variables: &[(&str, &str)]) -> Settings {
    let environment = variables
        .iter()
        .fold(Environment::empty(), |all, (name, value)| {
            all.with(*name, *value)
        });
    Settings::new("").with_environment(environment)
}

/// The value of the header after the framework added its name.
fn added(headers: &[(&str, &str)]) -> (HeaderMap, String) {
    let headers = headers.iter().map(|(name, value)| {
        let name: HeaderName = name.parse().unwrap();
        (name, HeaderValue::from_str(value).unwrap())
    });
    let mut headers: HeaderMap = headers.collect();
    UserAgent::new(&settings(&[])).add_to(&mut headers);
    let value = headers["user-agent"].to_str().unwrap().to_owned();
    (headers, value)
}

fn text(variables: &[(&str, &str)]) -> String {
    let agent = UserAgent::new(&settings(variables));
    agent.text().unwrap_or_default().to_owned()
}

#[test]
fn test_telemetry_disabled_env_var() {
    assert_eq!(USER_AGENT_DISABLED, "AGENT_FRAMEWORK_USER_AGENT_DISABLED");
    assert_eq!(text(&[(USER_AGENT_DISABLED, "True")]), "");
}

#[test]
fn test_user_agent_key() {
    let (headers, _) = added(&[]);
    let names: Vec<_> = headers.keys().map(HeaderName::as_str).collect();
    assert_eq!(names, ["user-agent"]);
}

#[test]
fn test_agent_framework_user_agent_format() {
    assert!(PRODUCT.starts_with("agent-framework-rust/"));
}

#[test]
fn test_agent_framework_user_agent_uses_core_distribution_version() {
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(PRODUCT, format!("agent-framework-rust/{version}"));
}

#[test]
fn test_feature_mask_disabled_env_var() {
    let name = "AGENT_FRAMEWORK_FEATURE_MASK_DISABLED";
    assert_eq!(FEATURE_MASK_DISABLED, name);
}

#[test]
fn test_feature_registry_version() {
    assert_eq!(FEATURE_LIST_VERSION, 1);
}

#[test]
fn test_mark_feature_used_accumulates_and_deduplicates() {
    let process = FreshProcess::start();
    mark_feature_used(AGENT);
    mark_feature_used(AGENT);
    // The number of workflows.
    mark_feature_used(2);
    assert_eq!(process.token().as_deref(), Some("v1.5"));
}

#[test]
fn test_mark_feature_used_supports_bit_127() {
    let mask = FeatureMask::new();
    assert!(mask.mark(127));
    assert_eq!(mask.token(), Some(format!("v1.{:x}", 1_u128 << 127)));
}

/// A negative number does not compile. A number above the last bit does nothing.
#[test]
fn test_mark_feature_used_rejects_out_of_range_bit() {
    let mask = FeatureMask::new();
    for feature in [128, 255] {
        assert!(!mask.mark(feature));
        mask.mark_unless_disabled(feature, &settings(&[]));
    }
    assert_eq!(mask.token(), None);
}

#[test]
fn test_feature_mask_env_var_disables_marking() {
    for value in ["true", "TRUE", "1"] {
        let mask = FeatureMask::new();
        let off = settings(&[(FEATURE_MASK_DISABLED, value)]);
        mask.mark_unless_disabled(AGENT, &off);
        assert_eq!(mask.token(), None);
        // The switch also stops a token that is there already.
        mask.mark(AGENT);
        assert_eq!(mask.token_unless_disabled(&off), None);
    }
}

#[test]
fn test_user_agent_env_var_disables_feature_mask() {
    let mask = FeatureMask::new();
    let off = settings(&[
        (USER_AGENT_DISABLED, "true"),
        (FEATURE_MASK_DISABLED, "false"),
    ]);
    mask.mark_unless_disabled(AGENT, &off);
    assert_eq!(mask.token(), None);
    mask.mark(AGENT);
    assert_eq!(mask.token_unless_disabled(&off), None);
}

#[test]
fn test_apply_feature_token_adds_and_refreshes_live_mask() {
    let _process = FreshProcess::start();
    let on = settings(&[]);
    let apply = |agent: &str| with_token(agent, feature_token(&on).as_deref()).into_owned();
    let agent = "foundry-hosting/agent-framework-python/1.0";
    mark_feature_used(0);
    let first = apply(agent);
    assert_eq!(first, format!("{agent} (feat=v1.1)"));
    mark_feature_used(2);
    assert_eq!(apply(&first), format!("{agent} (feat=v1.5)"));
    assert_eq!(apply(&apply(&first)), format!("{agent} (feat=v1.5)"));
}

#[test]
fn test_apply_feature_token_preserves_unrelated_comments() {
    let agent = "agent-framework-python/1.0 (custom=value)";
    let all = with_token(agent, Some("v1.1"));
    assert_eq!(all, format!("{agent} (feat=v1.1)"));
}

#[test]
fn test_remove_feature_token_strips_standalone_token() {
    assert_eq!(without_token("(feat=v1.1)"), "");
}

#[test]
fn test_apply_feature_token_removes_stale_token_when_disabled() {
    let process = FreshProcess::start();
    mark_feature_used(AGENT);
    assert!(process.token().is_some());
    let off = settings(&[(FEATURE_MASK_DISABLED, "true")]);
    let agent = UserAgent::new(&off).for_service("https://a.example.com", &["example.com"]);
    let stamped = |value: &'static str| {
        let mut headers = HeaderMap::new();
        headers.insert("user-agent", HeaderValue::from_static(value));
        agent.stamp(&mut headers);
        let value = headers.get("user-agent");
        value.map(|value| value.to_str().unwrap().to_owned())
    };
    assert_eq!(stamped("a/1.0 (feat=v1.5)").as_deref(), Some("a/1.0"));
    // Python sends an empty header here.
    assert_eq!(stamped("(feat=v1.5)"), None);
}

#[test]
fn test_mark_feature_used_is_thread_safe() {
    let mask = FeatureMask::new();
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let mask = &mask;
            scope.spawn(move || {
                for feature in (thread..128).step_by(8) {
                    mask.mark(feature);
                }
            });
        }
    });
    assert_eq!(mask.token(), Some(format!("v1.{}", "f".repeat(32))));
}

/// The names and numbers of the public list for Python that this version uses.
const PUBLIC_LIST: &str = "0 core.agent, 1 core.harness_agent, 2 core.workflow, 3 core.mcp, 4 core.tool_approval, \
    5 core.memory_provider, 6 core.skills_provider, 7 core.file_access_provider, 8 core.compaction_provider, 9 core.todo_provider, \
    10 core.agent_mode_provider, 11 core.background_agents_provider, 12 core.in_memory_history_provider, \
    13 core.file_history_provider, 14 core.file_skills_source, 15 core.in_memory_skills_source, 16 core.mcp_skills_source, \
    17 core.session_store, 18 core.agent_hooks, 19 core.vector_stores, 20 core.vector_store_history_provider, \
    21 core.vector_collection_context_provider, 32 orchestration.sequential, 33 orchestration.concurrent, \
    34 orchestration.group_chat, 35 orchestration.magentic, 36 orchestration.handoff, 48 foundry.chat_client, 49 foundry.agent, \
    50 foundry.memory, 51 foundry.embedding, 52 foundry.evals, 53 foundry.toolbox, 54 foundry_local, 55 foundry_hosting, 56 openai, \
    57 anthropic, 58 bedrock, 59 gemini, 60 mistral, 61 ollama, 62 claude, 63 copilotstudio, 64 github_copilot, 65 azure_ai_search, \
    66 azure_cosmos, 67 azure_contentunderstanding, 68 redis, 69 mem0, 70 purview, 71 a2a, 72 ag_ui, 73 chatkit, 74 devui, \
    75 declarative.agent, 76 declarative.workflow, 77 durabletask, 78 azurefunctions, 79 tools.shell, 80 monty, 81 hyperlight, \
    82 azure_cosmos_memory, 83 hosting, 84 hosting.a2a, 85 hosting.mcp, 86 hosting.responses, 87 hosting.telegram, 88 lab, \
    89 nvidia, 90 cohere, 91 foundry_hosting.a2a";

/// All code below `crates/<any>/src`, without the list itself.
fn sources(folder: &Path, all: &mut String) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, all);
        } else if path.extension().is_some_and(|it| it == "rs") && !path.ends_with("features.rs") {
            all.push_str(&fs::read_to_string(path).unwrap());
        }
    }
}

#[test]
fn test_declared_feature_indexes_match_registry() {
    let public: BTreeSet<(u8, &str)> = PUBLIC_LIST
        .split(", ")
        .map(|row| row.split_once(' ').unwrap())
        .map(|(number, name)| (number.parse().unwrap(), name))
        .collect();
    let numbers: BTreeSet<u8> = features::ALL.iter().map(|(number, _)| *number).collect();
    assert_eq!(
        numbers.len(),
        features::ALL.len(),
        "a number is there twice"
    );

    let mut code = String::new();
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for entry in fs::read_dir(crates).unwrap() {
        let folder = entry.unwrap().path().join("src");
        if folder.is_dir() {
            sources(&folder, &mut code);
        }
    }
    for feature in features::ALL {
        assert!(public.contains(feature), "{feature:?}");
        let name = feature.1.trim_start_matches("core.").to_ascii_uppercase();
        let use_of_it = format!("features::{}", name.replace('.', "_"));
        assert!(code.contains(&use_of_it), "no crate marks {feature:?}");
    }
}

#[test]
fn test_app_info_when_telemetry_enabled() {
    let agent = UserAgent::new(&settings(&[]));
    let (name, value) = agent.version_header().unwrap();
    assert_eq!(name, "agent-framework-version");
    assert!(value.starts_with("rust/"));
}

#[test]
fn test_app_info_when_telemetry_disabled() {
    let agent = UserAgent::new(&settings(&[(USER_AGENT_DISABLED, "true")]));
    assert_eq!(agent.version_header(), None);
}

#[test]
fn test_prepend_to_existing_user_agent() {
    let (_, value) = added(&[("User-Agent", "existing-agent/1.0")]);
    assert_eq!(value, format!("{PRODUCT} existing-agent/1.0"));
}

#[test]
fn test_prepend_to_empty_headers() {
    let (headers, value) = added(&[("Content-Type", "application/json")]);
    assert_eq!(value, PRODUCT);
    assert_eq!(headers["content-type"], "application/json");
}

#[test]
fn test_prepend_to_empty_dict() {
    assert_eq!(added(&[]).1, PRODUCT);
}

#[test]
fn test_modifies_original_dict() {
    let (headers, _) = added(&[("Other-Header", "value")]);
    assert_eq!(headers.len(), 2);
}

#[test]
fn test_prepend_to_lowercase_user_agent() {
    let (headers, value) = added(&[("user-agent", "existing-agent/1.0")]);
    assert_eq!(headers.len(), 1);
    assert_eq!(value, format!("{PRODUCT} existing-agent/1.0"));
}

#[test]
fn test_prepend_to_uppercase_user_agent() {
    let (headers, value) = added(&[("USER-AGENT", "existing-agent/2.0")]);
    assert_eq!(headers.len(), 1);
    assert_eq!(value, format!("{PRODUCT} existing-agent/2.0"));
}

#[test]
fn test_no_duplicate_user_agent_after_prepend() {
    let (headers, _) = added(&[("user-agent", "existing-agent/1.0")]);
    assert_eq!(headers.get_all("user-agent").iter().count(), 1);
}

#[test]
fn test_add_user_agent_prefix_adds_prefix() {
    let _process = FreshProcess::start();
    add_user_agent_prefix("test-host");
    assert_eq!(text(&[]), format!("test-host/{PRODUCT}"));
}

#[test]
fn test_add_user_agent_prefix_ignores_duplicates() {
    let _process = FreshProcess::start();
    add_user_agent_prefix("test-host");
    add_user_agent_prefix("test-host");
    assert_eq!(text(&[]), format!("test-host/{PRODUCT}"));
}

#[test]
fn test_add_user_agent_prefix_ignores_empty() {
    let _process = FreshProcess::start();
    // A text that could end the header and start another one is no name either.
    for bad in ["", "a b", "a\r\nx: y", "é"] {
        add_user_agent_prefix(bad);
        assert_eq!(text(&[]), PRODUCT);
    }
}

#[test]
fn test_add_user_agent_prefix_multiple() {
    let _process = FreshProcess::start();
    add_user_agent_prefix("outer");
    add_user_agent_prefix("inner");
    assert_eq!(text(&[]), format!("inner/outer/{PRODUCT}"));
}

const HOSTING: &str = "FOUNDRY_HOSTING_ENVIRONMENT";

#[test]
fn test_detect_hosted_env_var_truthy_adds_prefix() {
    let hosted = format!("foundry-hosting/{PRODUCT}");
    assert_eq!(text(&[(HOSTING, "production")]), hosted);
}

#[test]
fn test_detect_hosted_env_var_empty_skips_prefix() {
    assert_eq!(text(&[(HOSTING, "")]), PRODUCT);
}

#[test]
fn test_lazy_detection_on_get_user_agent() {
    let _process = FreshProcess::start();
    let hosted = [(HOSTING, "production")];
    assert!(text(&hosted).starts_with("foundry-hosting/"));
    // Only a client that reads the variable says so.
    assert_eq!(text(&[]), PRODUCT);
}
