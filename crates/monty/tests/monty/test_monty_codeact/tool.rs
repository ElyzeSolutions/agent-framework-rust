//! The settings of the tool.

use std::path::PathBuf;
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use agent_framework_monty::{
    CodeActApproval, FileMount, MontyCodeActProvider, MontyError, MontyOptions, MountMode,
    ResourceLimits, execute_code,
};
use agent_framework_testkit::tool;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::common::{Script, execute, idle, provider, with_tools};
use crate::helpers::{add_tool, mul_tool, turn_of};

fn dangerous_tool() -> Tool {
    tool("dangerous_tool", &["payload"], |values| {
        values["payload"].to_string()
    })
    .needs_approval()
}

fn names(tools: &[Tool]) -> Vec<&str> {
    tools.iter().map(Tool::name).collect()
}

fn asks(provider: &MontyCodeActProvider) -> bool {
    provider.tool().spec().needs_approval
}

#[test]
fn test_tool_construction_defaults() {
    let provider = idle(MontyOptions::default());
    let tool = provider.tool();
    assert_eq!(tool.name(), "execute_code");
    assert!(!tool.spec().needs_approval);
    assert!(provider.tools().is_empty());
}

#[tokio::test]
async fn test_execute_code_additional_properties_are_isolated_across_run_snapshots() {
    let principals = json!([{"tenant_id": "tenant-a", "user_id": "user-a"}]);
    let key = "agent_framework.security.principals";
    let properties = JsonMap::from_iter([
        ("source_integrity".to_owned(), "untrusted".into()),
        ("confidentiality".to_owned(), "user_identity".into()),
        (key.to_owned(), principals.clone()),
    ]);
    let options = || MontyOptions {
        additional_properties: properties.clone(),
        ..MontyOptions::default()
    };
    let provider = idle(options());
    let turn = turn_of(&provider).await;
    let alone = execute_code(Arc::new(Script::new([])), options()).unwrap();
    // A changed copy of one tool does not reach the next one.
    let changed = provider.tool().with_property(key, "changed");
    assert_eq!(changed.spec().additional_properties[key], "changed");
    for tool in [&provider.tool(), &turn.tools[0], &alone] {
        let known = &tool.spec().additional_properties;
        assert_eq!(known["source_integrity"], "untrusted");
        assert_eq!(known[key], principals);
    }
}

#[test]
fn test_add_remove_clear_tools_round_trip() {
    let provider = idle(MontyOptions::default());
    provider.add_tools([add_tool(), mul_tool()]);
    assert_eq!(names(&provider.tools()), ["add_tool", "mul_tool"]);
    assert!(provider.remove_tool("add_tool"));
    assert_eq!(names(&provider.tools()), ["mul_tool"]);
    assert!(!provider.remove_tool("missing"));
    provider.clear_tools();
    assert!(provider.tools().is_empty());
}

#[test]
fn test_approval_required_tool_gates_execute_code() {
    let provider = idle(with_tools(vec![add_tool()]));
    assert!(!asks(&provider));
    provider.add_tools([dangerous_tool()]);
    assert!(asks(&provider));
    provider.remove_tool("dangerous_tool");
    assert!(!asks(&provider));
}

#[test]
fn test_default_approval_mode_always_require_is_sticky() {
    let provider = idle(MontyOptions {
        approval: CodeActApproval::Always,
        ..with_tools(vec![add_tool()])
    });
    assert!(asks(&provider));
    provider.clear_tools();
    assert!(asks(&provider));
}

#[test]
fn test_create_run_tool_snapshots_current_state() {
    let provider = idle(with_tools(vec![add_tool()]));
    let run_tool = provider.tool();
    provider.add_tools([mul_tool()]);
    let text = &run_tool.spec().description;
    assert!(text.contains("add_tool") && !text.contains("mul_tool"));
    assert!(provider.tool().spec().description.contains("mul_tool"));
    assert!(!run_tool.is_same(&provider.tool()));
    assert_eq!(run_tool.spec().needs_approval, asks(&provider));
}

#[test]
fn test_build_serializable_state_matches_effective_config() {
    let state = idle(with_tools(vec![add_tool(), dangerous_tool()])).state();
    assert_eq!(state["runtime"], "monty");
    assert_eq!(state["approval_mode"], "always_require");
    assert_eq!(state["tool_names"], json!(["add_tool", "dangerous_tool"]));
    assert_eq!(state["workspace_root"], Value::Null);
    assert_eq!(state["file_mounts"], json!([]));
    // Here the limits that count are in the state, also the usual ones.
    assert_eq!(state["resource_limits"]["max_feed_duration_secs"], 30.0);
    assert_eq!(state["tool_description_format"], "compact");
}

#[test]
fn test_file_mounts_normalized_and_round_tripped() {
    let folder = tempfile::tempdir().unwrap();
    let make = |name: &str| {
        let path = folder.path().join(name);
        std::fs::create_dir(&path).unwrap();
        path.canonicalize().unwrap()
    };
    let (host_a, host_b) = (make("a"), make("b"));
    let same = host_a.to_str().unwrap();
    let provider = idle(MontyOptions {
        file_mounts: vec![
            FileMount::new(&host_a, same).unwrap(),
            FileMount::new(&host_b, "work/").unwrap(),
            FileMount::new(&host_a, "/data")
                .unwrap()
                .with_mode(MountMode::ReadOnly),
        ],
        ..MontyOptions::default()
    });
    let mounts = provider.file_mounts();
    let mounts: Vec<_> = mounts
        .iter()
        .map(|mount| (mount.mount_path(), mount.host_path(), mount.mode()))
        .collect();
    // On Windows, `C:\a` becomes `/C:/a`.
    #[cfg(unix)]
    assert_eq!(mounts[0], (same, host_a.as_path(), MountMode::Overlay));
    assert_eq!(mounts[1], ("/work", host_b.as_path(), MountMode::Overlay));
    assert_eq!(mounts[2], ("/data", host_a.as_path(), MountMode::ReadOnly));
}

fn workspace(root: PathBuf, file_mounts: Vec<FileMount>) -> MontyCodeActProvider {
    idle(MontyOptions {
        workspace_root: Some(root),
        file_mounts,
        ..MontyOptions::default()
    })
}

#[test]
fn test_workspace_root_auto_mounts_at_input() {
    let folder = tempfile::tempdir().unwrap();
    let mounts = workspace(folder.path().to_owned(), vec![]).all_mounts();
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0].mount_path(), "/input");
    assert_eq!(mounts[0].mode(), MountMode::ReadWrite);
}

#[test]
fn test_workspace_root_yields_to_explicit_input_mount() {
    let folder = tempfile::tempdir().unwrap();
    let explicit = folder.path().join("explicit");
    std::fs::create_dir(&explicit).unwrap();
    let mount = FileMount::new(&explicit, "/input").unwrap();
    let mount = mount.with_mode(MountMode::ReadOnly);
    let mounts = workspace(folder.path().to_owned(), vec![mount.clone()]).all_mounts();
    assert_eq!(mounts, [mount]);
    let real = explicit.canonicalize().unwrap();
    assert_eq!(mounts[0].host_path(), real);
}

#[test]
fn test_remove_file_mount_raises_on_missing() {
    let provider = idle(MontyOptions::default());
    assert!(!provider.remove_file_mount("/never-added"));
}

#[test]
fn test_resource_limits_round_trip() {
    let provider = idle(MontyOptions {
        limits: ResourceLimits {
            max_feed_duration: Some(Duration::from_secs(5)),
            ..ResourceLimits::default()
        },
        ..MontyOptions::default()
    });
    let limit = provider.limits().max_feed_duration;
    assert_eq!(limit, Some(Duration::from_secs(5)));
    let state = provider.state();
    assert_eq!(state["resource_limits"]["max_feed_duration_secs"], 5.0);
}

#[tokio::test]
async fn test_guest_execution_limit_defaults_unless_a_feed_duration_is_configured() {
    let usual = ResourceLimits::default();
    assert_eq!(usual.max_feed_duration, Some(Duration::from_secs(30)));
    let cases = [
        usual.clone(),
        ResourceLimits {
            max_memory: Some(1024),
            ..usual.clone()
        },
        ResourceLimits {
            max_turn_duration: Some(Duration::from_secs(2)),
            ..usual.clone()
        },
        ResourceLimits {
            max_feed_duration: Some(Duration::from_secs(5)),
            ..usual.clone()
        },
        ResourceLimits {
            max_feed_duration: None,
            ..usual
        },
    ];
    for limits in cases {
        let script = Script::default();
        let options = MontyOptions {
            limits: limits.clone(),
            ..MontyOptions::default()
        };
        let provider = provider(Arc::new(script.clone()), options);
        execute(&provider.tool(), "None").await;
        assert_eq!(script.last_limits(), limits);
        assert_eq!(*provider.limits(), limits);
        let feed = provider.state()["resource_limits"]
            .get("max_feed_duration_secs")
            .cloned();
        let expected = limits.max_feed_duration.map(|time| time.as_secs_f64());
        assert_eq!(feed, expected.map(Value::from));
    }
}

#[test]
fn test_execute_code_filtered_out_when_added_as_tool() {
    let spurious = tool("execute_code", &[], |_| String::new());
    let provider = idle(with_tools(vec![spurious, add_tool()]));
    assert_eq!(names(&provider.tools()), ["add_tool"]);
}

#[tokio::test]
async fn test_mount_helpers_validate_inputs_and_convert_mounts() {
    let folder = tempfile::tempdir().unwrap();
    let host = folder.path().join("host");
    std::fs::create_dir(&host).unwrap();
    let file = folder.path().join("file.txt");
    std::fs::write(&file, "x").unwrap();
    for (path, part) in [
        (" ", "must name"),
        ("/work/../escape", "must not contain '..'"),
        ("/", "must name"),
    ] {
        let error = FileMount::new(&host, path).unwrap_err();
        assert!(error.to_string().contains(part), "{path}: {error}");
    }
    for missing in [&file, &folder.path().join("missing")] {
        let error = FileMount::new(missing, "/work").unwrap_err();
        assert!(matches!(error, MontyError::NoDirectory(_)));
        assert!(error.to_string().contains("existing directory"));
    }

    // The interpreter gets the mount as it is.
    let mount = FileMount::new(&host, "/work").unwrap();
    let mount = mount.with_mode(MountMode::ReadWrite).with_write_limit(12);
    let script = Script::default();
    let options = MontyOptions {
        file_mounts: vec![mount.clone()],
        ..MontyOptions::default()
    };
    execute(&provider(Arc::new(script.clone()), options).tool(), "None").await;
    let program = script.last_program();
    assert_eq!(*program.mounts, [mount]);
    let mount = &program.mounts[0];
    assert_eq!(mount.mount_path(), "/work");
    assert_eq!(mount.host_path(), host.canonicalize().unwrap());
    assert_eq!(mount.mode().as_str(), "read-write");
    assert_eq!(mount.write_limit(), Some(12));
}
