//! Scripts in files. A runner of the program runs them.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_core::{BoxFuture, ToolContext, ToolError};
use agent_framework_skills::{
    FileScriptCall, FileSkill, FileSkillScript, SkillMembers, SkillScript, SkillScriptRunner,
};
use serde_json::{Value, json};

use super::super::support::{Output, failed, frontmatter, host, said, skill};
use super::absolute;

/// A skill that is not on the disk.
fn owner() -> FileSkill {
    let head = frontmatter("my-skill", "d");
    FileSkill::new(head, "Body", absolute("/skills/test"), SkillMembers::new())
}

fn script() -> FileSkillScript {
    FileSkillScript::new("run.py", absolute("/skills/test/run.py")).unwrap()
}

/// What the runner got.
#[derive(Clone, Default)]
struct Calls(Arc<Mutex<Vec<FileScriptCall>>>);

impl Calls {
    /// A runner that gives this text.
    fn runner(&self, text: &'static str) -> impl SkillScriptRunner + use<> {
        let calls = self.clone();
        move |call: FileScriptCall| {
            calls.0.lock().unwrap().push(call);
            std::future::ready(text)
        }
    }

    fn all(&self) -> Vec<FileScriptCall> {
        self.0.lock().unwrap().clone()
    }

    fn one(&self) -> FileScriptCall {
        let [call] = <[_; 1]>::try_from(self.all()).unwrap();
        call
    }
}

/// A type of the program that runs scripts.
struct CustomRunner;

impl SkillScriptRunner for CustomRunner {
    fn run(&self, _: FileScriptCall) -> BoxFuture<'_, Output> {
        Box::pin(async { Ok(vec![Content::text("custom result")]) })
    }
}

async fn run_with(script: &FileSkillScript, arguments: Value, context: ToolContext) -> Output {
    script.run(&owner(), arguments, context).await
}

async fn run(script: &FileSkillScript, arguments: Value) -> Output {
    run_with(script, arguments, ToolContext::default()).await
}

mod test_skill_script {
    use super::*;

    #[test]
    fn test_full_path_set_explicitly() {
        let path = absolute("/skills/my-skill/scripts/gen.py");
        let script = FileSkillScript::new("gen.py", &path).unwrap();
        assert_eq!(script.path(), Path::new(&path));
    }

    #[tokio::test]
    async fn test_runner_stored() {
        let script = script().with_runner(CustomRunner);
        assert_eq!(said(run(&script, Value::Null).await), "custom result");
    }

    #[tokio::test]
    async fn test_runner_none_by_default() {
        let error = failed(run(&script(), Value::Null).await);
        assert!(error.message().contains("requires a runner"));
    }
}

mod test_skill_script_run {
    use super::super::Disk;
    use super::*;

    #[tokio::test]
    async fn test_run_with_invocation_retains_file_validation() {
        let disk = Disk::new();
        let calls = Calls::default();
        let script = FileSkillScript::new("missing.py", disk.at("missing.py"))
            .and_then(|script| script.within(disk.path(), disk.path()))
            .unwrap()
            .with_runner(calls.runner("ran"));
        let error = failed(run(&script, Value::Null).await);
        assert!(error.message().contains("not found"), "{error}");
        assert!(calls.all().is_empty());
    }

    #[tokio::test]
    async fn test_run_file_based_with_runner() {
        let calls = Calls::default();
        let script = script().with_runner(calls.runner("runner_result"));
        let output = run(&script, json!({"key": "val"})).await;
        assert_eq!(said(output), "runner_result");
        let call = calls.one();
        assert_eq!(call.skill.path(), owner().path());
        assert_eq!(call.script.name(), "run.py");
        assert_eq!(call.arguments, json!({"key": "val"}));
    }

    #[tokio::test]
    async fn test_run_file_based_with_async_runner() {
        let runner = async |_: FileScriptCall| {
            tokio::task::yield_now().await;
            "async_runner"
        };
        let script = script().with_runner(runner);
        assert_eq!(said(run(&script, Value::Null).await), "async_runner");
    }

    #[tokio::test]
    async fn test_run_file_based_without_runner_raises() {
        let error = failed(run(&script(), Value::Null).await);
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(
            error.message(),
            "Script 'run.py' requires a runner. Provide a script_runner for file-based scripts."
        );
    }

    #[tokio::test]
    async fn test_run_file_based_with_non_file_skill_raises_type_error() {
        let script = script().with_runner(CustomRunner);
        let skill = skill("s", "d", "c");
        let output = script.run(&skill, Value::Null, ToolContext::default());
        let error = failed(output.await);
        assert_eq!(error.kind(), ErrorKind::InvalidType);
        assert!(error.message().contains("requires a FileSkill"));
    }

    fn refuses(path: &str, expected: &str) {
        let error = FileSkillScript::new("run.py", path).unwrap_err();
        assert_eq!(error.message(), expected);
    }

    #[test]
    fn test_full_path_rejects_relative() {
        let expected = "full_path must be an absolute path, got: 'scripts/run.py'";
        refuses("scripts/run.py", expected);
    }

    #[test]
    fn test_full_path_rejects_empty() {
        refuses("", "full_path cannot be empty.");
        refuses("  ", "full_path cannot be empty.");
    }

    /// The folder of the skill can be the root itself. Then the check starts there.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_skill_dir_remains_supported() {
        let disk = Disk::new();
        let file = disk.write("real/run.py", "code");
        let link = disk.at("link");
        std::os::unix::fs::symlink(file.parent().unwrap(), &link).unwrap();
        let script = FileSkillScript::new("run.py", link.join("run.py")).unwrap();
        let script = script.within(&link, &link).unwrap();
        assert_eq!(script.path(), link.join("run.py"));
        assert_eq!(script.source().await.unwrap(), "code");
    }

    /// With a root above it, the folder of the skill is checked too.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_trusted_root_is_retained_alongside_skill_dir() {
        let disk = Disk::new();
        let file = disk.write("real/run.py", "code");
        let link = disk.at("link");
        std::os::unix::fs::symlink(file.parent().unwrap(), &link).unwrap();
        let script = FileSkillScript::new("run.py", link.join("run.py")).unwrap();
        let script = script.within(disk.path(), &link).unwrap();
        let error = script.source().await.unwrap_err();
        assert!(error.message().contains("symbolic link"), "{error}");
    }

    #[test]
    fn test_skill_dir_outside_trusted_root_raises() {
        let root = absolute("/skills/root");
        let folder = absolute("/skills/elsewhere");
        let script = FileSkillScript::new("run.py", format!("{folder}/run.py")).unwrap();
        let script = script.within(Path::new(&root), Path::new(&folder));
        let error = script.unwrap_err();
        assert_eq!(
            error.message(),
            format!("skill_dir '{folder}' must reside at or beneath trusted_root '{root}'.")
        );
    }
}

mod test_file_skill_script_context {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::sync::Barrier;

    use super::super::Disk;
    use super::*;

    #[tokio::test]
    async fn test_runner_receives_original_context_and_arguments() {
        for arguments in [
            Value::Null,
            json!({"ctx": "model", "tenant_id": "model"}),
            json!(["--tenant", "model"]),
        ] {
            let calls = Calls::default();
            let script = script().with_runner(calls.runner("ok"));
            let values = json!({"tenant_id": "host", "skill": "host", "args": "host"});
            let context = host(values.clone());
            said(run_with(&script, arguments.clone(), context).await);
            let call = calls.one();
            assert_eq!(call.arguments, arguments);
            assert_eq!(
                &Value::Object(call.context.values.all_json().clone()),
                &values
            );
            assert_eq!(call.script.name(), "run.py");
            let expected = json!({"type": "array", "items": {"type": "string"}});
            assert_eq!(call.script.parameters_schema(), Some(&expected));
        }
    }

    #[tokio::test]
    async fn test_runner_failure_propagates_without_retry() {
        for kind in [
            ErrorKind::InvalidType,
            ErrorKind::Other,
            ErrorKind::Cancelled,
        ] {
            let count = Arc::new(AtomicUsize::new(0));
            let runner = {
                let count = Arc::clone(&count);
                move |_: FileScriptCall| {
                    count.fetch_add(1, Ordering::Relaxed);
                    let error = ToolError::Failed(Error::new(kind, "Runner failed"));
                    std::future::ready(Err::<String, _>(error))
                }
            };
            let error = failed(run(&script().with_runner(runner), Value::Null).await);
            assert_eq!((error.kind(), error.message()), (kind, "Runner failed"));
            assert_eq!(count.load(Ordering::Relaxed), 1);
        }
    }

    /// A script on the disk that is not there.
    fn missing(disk: &Disk) -> FileSkillScript {
        let script = FileSkillScript::new("missing.py", disk.at("missing.py")).unwrap();
        script.within(disk.path(), disk.path()).unwrap()
    }

    #[tokio::test]
    async fn test_validation_precedes_runner() {
        let (disk, calls) = (Disk::new(), Calls::default());
        let no_runner = failed(run(&missing(&disk), Value::Null).await);
        assert!(no_runner.message().contains("requires a runner"));

        let script = missing(&disk).with_runner(calls.runner("ran"));
        let no_file = failed(run(&script, Value::Null).await);
        assert!(no_file.message().contains("not found"));

        let code = skill("s", "d", "Body");
        let output = script.run(&code, Value::Null, ToolContext::default());
        assert!(
            failed(output.await)
                .message()
                .contains("requires a FileSkill")
        );
        assert!(calls.all().is_empty());
    }

    #[tokio::test]
    async fn test_file_is_revalidated_on_every_run() {
        let (disk, calls) = (Disk::new(), Calls::default());
        let path: PathBuf = disk.write("run.py", "# Script executed by the runner\n");
        let script = FileSkillScript::new("run.py", &path)
            .and_then(|script| script.within(disk.path(), disk.path()))
            .unwrap()
            .with_runner(calls.runner("executed"));
        assert_eq!(said(run(&script, Value::Null).await), "executed");
        std::fs::remove_file(path).unwrap();
        let error = failed(run(&script, Value::Null).await);
        assert!(error.message().contains("not found"));
        assert_eq!(calls.all().len(), 1);
    }

    #[tokio::test]
    async fn test_concurrent_invocations_keep_runner_context_separate() {
        let both = Arc::new(Barrier::new(2));
        let runner = move |call: FileScriptCall| {
            let both = Arc::clone(&both);
            async move {
                both.wait().await;
                call.context.values.all_json()["tenant_id"].clone()
            }
        };
        let script = script().with_runner(runner);
        let run = |tenant| run_with(&script, Value::Null, host(json!({"tenant_id": tenant})));
        let runs = async { tokio::join!(run("first"), run("second")) };
        let (first, second) = tokio::time::timeout(Duration::from_secs(5), runs)
            .await
            .unwrap();
        assert_eq!(
            (said(first), said(second)),
            ("first".into(), "second".into())
        );
    }
}

mod test_skill_script_parameters_schema {
    use super::*;

    #[test]
    fn test_none_for_file_based_script() {
        let expected = json!({"type": "array", "items": {"type": "string"}});
        assert_eq!(script().parameters_schema(), Some(&expected));
    }
}

mod test_array_style_script_args {
    use agent_framework_skills::{Skill, SkillsProvider};

    use super::super::super::support::ready;
    use super::*;

    async fn passes(arguments: Value) {
        let calls = Calls::default();
        let script = script().with_runner(calls.runner("ok"));
        assert_eq!(said(run(&script, arguments.clone()).await), "ok");
        assert_eq!(calls.one().arguments, arguments);
    }

    #[tokio::test]
    async fn test_file_script_passes_list_to_runner() {
        passes(json!(["input.docx", "--output", "result.idx"])).await;
    }

    #[tokio::test]
    async fn test_file_script_passes_dict_to_runner() {
        passes(json!({"key": "val"})).await;
    }

    #[tokio::test]
    async fn test_file_script_passes_none_to_runner() {
        passes(Value::Null).await;
    }

    #[test]
    fn test_file_script_parameters_schema_returns_array() {
        let expected = json!({"type": "array", "items": {"type": "string"}});
        assert_eq!(script().parameters_schema(), Some(&expected));
    }

    #[tokio::test]
    async fn test_run_skill_script_with_list_args_via_provider() {
        let calls = Calls::default();
        let mut members = SkillMembers::new();
        let script = script().with_runner(calls.runner("list_result"));
        members.add_script(script).unwrap();
        let head = frontmatter("my-skill", "test");
        let skill = FileSkill::new(head, "Body", absolute("/skills/test"), members);
        let provider = SkillsProvider::new([Arc::new(skill) as Arc<dyn Skill>]);
        let arguments = json!(["input.docx", "--verbose"]);
        let output = ready(&provider).await;
        let output = output.run("my-skill", "run.py", arguments.clone()).await;
        assert_eq!(said(output), "list_result");
        assert_eq!(calls.one().arguments, arguments);
    }
}
