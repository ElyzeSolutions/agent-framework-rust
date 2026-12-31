use std::fmt::Write as _;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{ContextProvider, Tool, Turn};
use agent_framework_tools::code_act::parts::CodeValidator;
use agent_framework_tools::code_act::{
    CodeActError, CodeActOptions, CodeActProvider, FileMount, ValidationOptions,
};
use serde_json::{Value, json};
use tempfile::tempdir;

use crate::code::{cause, function, output, python, run, texts};
use crate::{code_cases as cases, os_cases};

const VALIDATOR: &str = include_str!("../../src/code_act/python/validator.py");
const DETAIL: &str = "synthetic backend diagnostic";
const INNER: &str = "synthetic inner diagnostic";

#[expect(clippy::unnecessary_wraps, reason = "the options have it like this")]
fn list(names: &[&str]) -> Option<Vec<String>> {
    Some(names.iter().map(|&name| name.to_owned()).collect())
}

/// A tool whose error has a cause.
fn failing() -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema("failing_tool", "", schema, async |_: Value, _| {
        tokio::task::yield_now().await;
        let cause = std::io::Error::other(INNER);
        let error = Error::new(ErrorKind::ToolExecution, DETAIL).with_source(cause);
        Err::<String, _>(error)
    })
}

fn with_failing(detailed_errors: bool) -> CodeActOptions {
    CodeActOptions {
        tools: vec![failing()],
        detailed_errors,
        ..CodeActOptions::default()
    }
}

fn validator(script: Option<&str>, folder: &std::path::Path, timeout: u64) -> CodeValidator {
    let script = script.map(|text| {
        let path = folder.join("probe_validator.py");
        std::fs::write(&path, text).unwrap();
        path
    });
    let options = ValidationOptions {
        script,
        ..ValidationOptions::default()
    };
    CodeValidator::new(python(), Duration::from_secs(timeout), options)
}

/// The reason why the check refuses the code. The code must not start.
async fn rejection(validation: ValidationOptions, code: &str) -> String {
    let folder = tempdir().unwrap();
    let marker = folder.path().join("started");
    let runner = folder.path().join("runner.py");
    let script = format!("open({}, 'w').close()\n", json!(marker));
    std::fs::write(&runner, script).unwrap();
    let options = CodeActOptions {
        runner_script: Some(runner),
        validation: Some(validation),
        ..CodeActOptions::default()
    };
    let error = run(&function(options), code).await;
    assert!(!marker.exists(), "the code started: {code}");
    let error = error.expect_err(code);
    let CodeActError::Rejected(reason) = cause(&error) else {
        panic!("{code}: {error:?}");
    };
    assert!(reason.contains("not allowed"), "{code}: {reason}");
    reason.clone()
}

async fn assert_capability(validation: ValidationOptions, code: &str, name: &str) {
    let reason = rejection(validation, code).await;
    assert!(reason.contains("capability"), "{code}: {reason}");
    assert!(reason.contains(&format!("'{name}'")), "{code}: {reason}");
}

#[tokio::test]
async fn execute_code_prints_and_returns_result_async() {
    let text = output(CodeActOptions::default(), "print('hello world')\n1 + 2").await;
    assert_eq!(text, "hello world\n\nresult:\n3");
}

#[tokio::test]
async fn execute_code_host_errors_respect_detailed_policy_async() {
    let code = "for call in (failing_tool, lambda: call_tool('failing_tool')):\n    \
                try:\n        await call()\n    except Exception as exc:\n        print(str(exc))";
    for detailed in [false, true] {
        let text = output(with_failing(detailed), code).await;
        let expected = if detailed {
            format!("ToolExecution: {DETAIL}: {INNER}\n")
        } else {
            "RuntimeError: Host tool execution failed.\n".to_owned()
        };
        assert_eq!(text, expected.repeat(2));
    }
}

#[tokio::test]
async fn execute_code_uncaught_host_errors_preserve_failure_async() {
    for detailed in [false, true] {
        let tool = function(with_failing(detailed));
        let error = run(&tool, "await failing_tool()").await.unwrap_err();
        let CodeActError::Failed(text) = cause(&error) else {
            panic!("{error:?}");
        };
        assert_eq!(text.contains("Host tool execution failed."), !detailed);
        assert_eq!(text.contains(DETAIL), detailed);
        assert_eq!(text.contains(INNER), detailed);
    }
}

#[tokio::test]
async fn provider_host_error_policy_is_captured_at_construction_async() {
    let code = "try:\n    await failing_tool()\nexcept Exception as exc:\n    print(str(exc))";
    for detailed in [false, true] {
        let mut options = with_failing(detailed);
        let provider = CodeActProvider::new(python(), options.clone()).unwrap();
        options.detailed_errors = !detailed;
        drop(options);
        let mut turn = Turn::default();
        provider.before_run(&mut turn).await.unwrap();
        let contents = run(&turn.tools[0], code).await.unwrap();
        assert_eq!(texts(&contents).contains(DETAIL), detailed);
    }
}

#[tokio::test]
async fn execute_code_allows_ast_validated_formatting_async() {
    let code = "value = 42\nprint(format(value, '04d'))\nf'{value:x}'";
    let text = output(CodeActOptions::default(), code).await;
    assert_eq!(text, "0042\n\nresult:\n\"2a\"");
}

#[tokio::test]
async fn execute_code_validation_blocks_disallowed_import_async() {
    let tool = function(CodeActOptions::default());
    let error = run(&tool, "import subprocess").await.unwrap_err();
    assert!(matches!(cause(&error), CodeActError::Rejected(_)));
}

#[tokio::test]
async fn execute_code_validation_blocks_loader_access_before_runner_starts_async() {
    for code in cases::LOADER_ACCESS {
        rejection(ValidationOptions::default(), code).await;
    }
}

#[tokio::test]
async fn execute_code_validation_blocks_string_format_traversal_before_runner_starts_async() {
    for code in cases::STRING_FORMAT {
        rejection(ValidationOptions::default(), code).await;
    }
}

#[tokio::test]
async fn execute_code_validation_blocks_runtime_evaluation_before_runner_starts_async() {
    for (code, name) in cases::RUNTIME_EVALUATION {
        assert_capability(ValidationOptions::default(), code, name).await;
    }
}

#[tokio::test]
async fn execute_code_validation_blocks_frame_access_before_runner_starts_async() {
    for (code, name) in cases::FRAME_ACCESS {
        assert_capability(ValidationOptions::default(), code, name).await;
    }
}

#[tokio::test]
async fn execute_code_validation_blocks_private_process_capabilities_before_runner_starts_async() {
    for (code, name) in cases::PROCESS_CAPABILITIES {
        assert_capability(ValidationOptions::default(), code, name).await;
    }
}

#[tokio::test]
async fn execute_code_validation_capability_restrictions_survive_custom_lists_async() {
    for (code, name, is_empty) in cases::WITH_OWN_LISTS {
        let (imports, builtins): (&[_], &[_]) = if is_empty {
            (&[], &[])
        } else {
            (&["typing", "functools", "asyncio", "injected"], &["int"])
        };
        let validation = ValidationOptions {
            allowed_imports: list(imports),
            blocked_imports: list(&[]),
            allowed_builtins: list(builtins),
            blocked_builtins: list(&[]),
            script: None,
        };
        assert_capability(validation, code, name).await;
    }
}

#[tokio::test]
async fn execute_code_validation_blocks_explicit_yield_before_runner_starts_async() {
    for (code, node) in [
        ("def values():\n    yield 1", "Yield"),
        ("def values():\n    yield from [1]", "YieldFrom"),
    ] {
        let reason = rejection(ValidationOptions::default(), code).await;
        assert!(reason.contains(&format!("AST node type '{node}'")));
    }
}

#[tokio::test]
async fn execute_code_allows_non_evaluating_typing_and_helpers_async() {
    for (code, expected) in cases::ALLOWED_HELPERS {
        let text = output(CodeActOptions::default(), code).await;
        assert!(text.contains(expected), "{code}: {text}");
    }
}

#[tokio::test]
async fn execute_code_validation_lists_replace_defaults_async() {
    for (name, is_empty, code, is_allowed) in cases::LISTS {
        let own = |names| if is_empty { list(&[]) } else { list(names) };
        let mut validation = ValidationOptions::default();
        match name {
            "AllowedImports" => validation.allowed_imports = own(&["collections"]),
            "BlockedImports" => {
                validation.allowed_imports = list(&["math", "sys"]);
                validation.blocked_imports = own(&["math"]);
            }
            "AllowedBuiltins" => validation.allowed_builtins = own(&["str"]),
            "BlockedBuiltins" => validation.blocked_builtins = own(&["print"]),
            name => panic!("{name}"),
        }
        let tool = function(CodeActOptions {
            validation: Some(validation),
            ..CodeActOptions::default()
        });
        match run(&tool, code).await {
            Ok(_) => assert!(is_allowed, "{name} {is_empty} {code}"),
            Err(error) => {
                assert!(!is_allowed, "{name} {is_empty} {code}: {error:?}");
                assert!(matches!(cause(&error), CodeActError::Rejected(_)));
            }
        }
    }
}

#[tokio::test]
async fn execute_code_custom_blocked_builtins_can_allow_loader_access_async() {
    let validation = ValidationOptions {
        blocked_builtins: list(&[]),
        ..ValidationOptions::default()
    };
    let options = CodeActOptions {
        validation: Some(validation),
        ..CodeActOptions::default()
    };
    let text = output(options, "print(__loader__ is not None)").await;
    assert_eq!(text, "True\n");
}

#[tokio::test]
async fn execute_code_validation_blocks_disallowed_os_access_before_runner_starts_async() {
    for code in os_cases::OS_ACCESS {
        rejection(ValidationOptions::default(), code).await;
    }
}

#[tokio::test]
async fn execute_code_validation_blocks_late_bound_os_access_before_runner_starts_async() {
    for code in os_cases::LATE_OS_ACCESS {
        let reason = rejection(ValidationOptions::default(), code).await;
        assert!(!reason.contains("finite bound"), "{code}: {reason}");
    }
}

#[tokio::test]
async fn execute_code_validation_blocks_long_loop_carried_aliases_before_runner_starts_async() {
    for count in [2, 8, 64] {
        let mut code = "import os\n".to_owned();
        for index in 0..count {
            let _ = writeln!(code, "cap{index} = None");
        }
        let _ = write!(
            code,
            "cap{count} = os\nfor iteration in range({}):\n    if iteration == {count}:\n        cap0.popen()\n",
            count + 1
        );
        for index in 0..count {
            let _ = writeln!(code, "    cap{index} = cap{}", index + 1);
        }
        let reason = rejection(ValidationOptions::default(), &code).await;
        assert!(!reason.contains("finite bound"), "{count}: {reason}");
    }
}

/// Loads the check of this crate inside of a test program.
fn probe(folder: &std::path::Path, script: &str) -> CodeValidator {
    let path = folder.join("validator.py");
    std::fs::write(&path, VALIDATOR).unwrap();
    let head = format!(
        "import runpy\nimport sys\nsys.stdin.read()\nnamespace = runpy.run_path({})\n",
        json!(path)
    );
    validator(Some(&(head + script)), folder, 10)
}

#[tokio::test]
async fn validator_provenance_visits_scale_with_alias_chain_length_async() {
    const SCRIPT: &str = r#"
class CountingValidator(namespace["_CodeValidator"]):
    def __init__(self):
        super().__init__()
        self.propagations = 0
    def _track_os_provenance(self, target, value):
        if self._collecting_provenance:
            self.propagations += 1
        super()._track_os_provenance(target, value)
code = "import os\nif False:\n"
code += "".join(f"    cap{index} = cap{index + 1}\n" for index in range(alias_count))
code += f"    cap{alias_count} = os\n"
validator = CountingValidator()
validator.validate(code)
assert validator._os_aliases["cap0"] == {("os",)}
assert validator.propagations <= 2 * (alias_count + 1), validator.propagations
"#;
    for count in [250, 2000] {
        let folder = tempdir().unwrap();
        let script = format!("alias_count = {count}\n{SCRIPT}");
        let validator = probe(folder.path(), &script);
        validator.validate("print('safe')").await.unwrap();
    }
}

#[tokio::test]
async fn validator_provenance_cycles_converge_async() {
    let folder = tempdir().unwrap();
    let validator = validator(None, folder.path(), 10);
    for (code, is_allowed) in os_cases::CYCLES {
        match validator.validate(code).await {
            Ok(()) => assert!(is_allowed, "{code}"),
            Err(CodeActError::Rejected(reason)) => {
                assert!(!is_allowed, "{code}: {reason}");
                assert!(reason.contains("not allowed"), "{reason}");
                assert!(!reason.contains("finite bound") && !reason.contains("exceeded"));
            }
            Err(error) => panic!("{error}"),
        }
    }
}

#[tokio::test]
async fn validator_resets_provenance_and_preserves_os_policy_overrides_async() {
    const SCRIPT: &str = r#"
validator_type = namespace["_CodeValidator"]
validation_error = namespace["CodeValidationError"]
def assert_rejected(validator, code):
    try:
        validator.validate(code)
    except validation_error:
        return
    raise AssertionError("Expected OS policy rejection")
validator = validator_type()
validator.validate("import os\ncap = os")
validator.validate("cap.popen()")
assert_rejected(validator, "import os\nos.popen()")
validator.validate("print('safe')")
assert_rejected(validator_type(allowed_os_attrs=set()), "import os\nos.path")
custom = validator_type(allowed_os_attrs={"getpid"})
custom.validate("def use():\n    return cap.getpid()\nimport os\ncap = os\nuse()")
assert_rejected(custom, "import os\nos.getpid.unknown")
assert_rejected(custom, "import os\nos.path")
"#;
    let folder = tempdir().unwrap();
    let validator = probe(folder.path(), SCRIPT);
    validator.validate("print('safe')").await.unwrap();
}

#[tokio::test]
async fn execute_code_allows_permitted_os_access_async() {
    for code in os_cases::ALLOWED_OS_ACCESS {
        output(CodeActOptions::default(), code).await;
    }
}

/// `PATH` is a variable that this process has in each test.
#[tokio::test]
async fn execute_code_default_environment_does_not_inherit_parent_variables_async() {
    assert!(std::env::var_os("PATH").is_some());
    let code = "import os\nprint(os.environ.get('PATH', 'NOT_FOUND'))";
    let text = output(CodeActOptions::default(), code).await;
    assert_eq!(text, "NOT_FOUND\n");
}

#[tokio::test]
async fn execute_code_explicit_environment_does_not_inherit_other_parent_variables_async() {
    let options = CodeActOptions {
        environment: [("AF_CHILD".into(), "child value é".into())].into(),
        ..CodeActOptions::default()
    };
    let code = "import os\nprint(os.environ.get('AF_CHILD'), os.environ.get('PATH', 'NOT_FOUND'))";
    assert_eq!(output(options, code).await, "child value é NOT_FOUND\n");
}

#[tokio::test]
async fn execute_code_captures_files_in_writable_mount_async() {
    let folder = tempdir().unwrap();
    let options = CodeActOptions {
        file_mounts: vec![FileMount::new(folder.path(), "/output").unwrap()],
        ..CodeActOptions::default()
    };
    let path = json!(folder.path().join("out.txt"));
    let code = format!("from pathlib import Path\nPath({path}).write_text('captured')");
    let contents = run(&function(options), &code).await.unwrap();
    let files: Vec<_> = contents
        .iter()
        .filter_map(|content| content.additional_properties.get("path"))
        .collect();
    assert_eq!(files, ["/output/out.txt"]);
}

#[tokio::test]
async fn execute_code_unknown_tool_name_returns_error_to_generated_code_async() {
    let code = "try:\n    await call_tool('definitely_not_registered', x=1)\n    print('NO_ERROR')\n\
                except Exception as exc:\n    print(type(exc).__name__ + ': ' + str(exc))";
    let text = output(CodeActOptions::default(), code).await;
    let expected = "RuntimeError: UnknownTool: Unknown tool: definitely_not_registered\n";
    assert_eq!(text, expected);
}

#[tokio::test]
async fn execute_code_tool_throwing_exception_propagates_to_generated_code_async() {
    let schema = json!({
        "type": "object",
        "properties": {"message": {"type": "string"}},
        "required": ["message"],
    });
    let faulty = Tool::with_schema("faulty", "", schema, async |arguments: Value, _| {
        let text = format!("intentional: {}", arguments["message"].as_str().unwrap());
        Err::<String, _>(std::io::Error::other(text))
    });
    let code = "try:\n    await call_tool('faulty', message='boom')\n    print('NO_ERROR')\n\
                except Exception as exc:\n    print(str(exc))";
    for (detailed_errors, expected) in [
        (false, "RuntimeError: Host tool execution failed.\n"),
        (true, "Other: intentional: boom\n"),
    ] {
        let options = CodeActOptions {
            tools: vec![faulty.clone()],
            detailed_errors,
            ..CodeActOptions::default()
        };
        assert_eq!(output(options, code).await, expected);
    }
}

#[tokio::test]
async fn validator_timeout_kills_process_and_throws_async() {
    let folder = tempdir().unwrap();
    let script = "import time\nwhile True:\n    time.sleep(60)\n";
    let validator = validator(Some(script), folder.path(), 1);
    let error = validator.validate("print('x')").await.unwrap_err();
    let expected = "Code validation exceeded 1 seconds.";
    assert!(matches!(error, CodeActError::Rejected(reason) if reason == expected));
}
