//! `AgentSkillsProviderTests`: the texts of the tools, and what the source gets.

mod errors;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ContextProvider, ToolError, Turn};
use agent_framework_skills::{
    FileScriptCall, InlineSkillScript, Skill, SkillsProvider, SkillsSource, SkillsSourceContext,
};
use agent_framework_testkit::{FakeClient, Play, answer, contents, options, say};
use serde_json::json;

use crate::disk::Disk;
use crate::support::{CountingSource, call, skill, text, tool_names, turn};

/// The usual provider of a source of the program asks it before each run. The cache is a part that the program adds, see
/// `build_with_cache_enabled_caches_skills_async`. A provider of folders has the cache, so its disk is read one time.
#[tokio::test]
async fn build_default_options_caches_skills_async() {
    let disk = Disk::new();
    disk.skill("default-skill");
    let provider = SkillsProvider::from_files(disk.source());
    assert_eq!(turn(&provider).await.instructions.len(), 1);
    std::fs::remove_dir_all(disk.at("default-skill")).unwrap();
    assert_eq!(turn(&provider).await.instructions.len(), 1);
}

#[tokio::test]
async fn build_with_caching_enabled_caches_skills_async() {
    let calls = Arc::new(AtomicUsize::new(0));
    let source = CountingSource {
        calls: Arc::clone(&calls),
        skills: vec![skill("cached-skill").into()],
    };
    let cached = agent_framework_skills::CachingSkillsSource::new(source);
    let provider = SkillsProvider::from_source(cached);
    let (first, second) = (turn(&provider).await, turn(&provider).await);
    let skills = |turn: &Turn| format!("{:?}", turn.instructions);
    assert_eq!(skills(&first), skills(&second));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn builder_use_file_script_runner_after_use_file_skills_runner_is_used_async() {
    let disk = Disk::new();
    disk.skill("builder-skill");
    disk.write("builder-skill/scripts/run.py", "print('ok')");
    let source = disk
        .source()
        .with_script_runner(async |call: FileScriptCall| {
            use agent_framework_skills::SkillScript as _;
            format!("executed {}", call.script.name())
        });
    let turn = turn(&SkillsProvider::from_files(source)).await;
    assert!(tool_names(&turn).contains(&"run_skill_script"));
    let arguments = json!({"skill_name": "builder-skill", "script_name": "scripts/run.py"});
    let output = call(&turn, "run_skill_script", arguments).await;
    assert_eq!(text(output), "executed scripts/run.py");
}

#[test]
fn constructor_prompt_without_skills_placeholder_throws_argument_exception() {
    let provider = SkillsProvider::new([skill("any-skill")]);
    let Err(error) = provider.with_template("No skills placeholder here") else {
        panic!("the template is wrong");
    };
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("{skills}"));
}

/// Keeps the context of the last question.
#[derive(Clone, Default)]
struct Capturing(Arc<Mutex<Option<SkillsSourceContext>>>);

impl SkillsSource for Capturing {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        *self.0.lock().unwrap() = Some(context.clone());
        Box::pin(std::future::ready(Ok(Vec::new())))
    }
}

#[tokio::test]
async fn invoking_core_async_passes_agent_and_session_to_source_context_async() {
    let source = Capturing::default();
    let provider = SkillsProvider::from_source(source.clone());
    let mut turn = Turn::default();
    turn.agent.name = Some("tenant-agent".into());
    provider.before_run(&mut turn).await.unwrap();
    let context = source.0.lock().unwrap().take().unwrap();
    assert_eq!(context.agent.name.as_deref(), Some("tenant-agent"));
    // It is the same session, not a copy: what one side writes, the other side reads.
    let session = context.session.unwrap();
    turn.session.set_service_id(Some(json!("a")));
    assert_eq!(session.service_id(), Some(json!("a")));
}

/// The text that the model gets for a script that fails with `boom-script`.
async fn text_of_failure(shows_errors: bool) -> String {
    let explode = InlineSkillScript::without_arguments("explode", |_| {
        std::future::ready(Err::<String, _>(ToolError::message("boom-script")))
    });
    let skill = skill("script-skill").with_script(explode.unwrap()).unwrap();
    let provider = SkillsProvider::new([skill]).run_without_approval();
    let turn = turn(&provider).await;
    let arguments = json!({"skill_name": "script-skill", "script_name": "explode"});
    let call = Content::function_call("1", "run_skill_script", arguments.to_string());
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let play = Play::new(&client, options(&turn.tools));
    let play = play.config(|config| config.shows_errors_to_model = shows_errors);
    let played = play.run(false).await;
    let contents = contents(&played.response().messages).into_iter();
    let results: Vec<_> = contents.filter_map(Content::as_function_result).collect();
    results[0].text().to_owned()
}

/// The setting belongs to the tool loop and counts for all tools, not only for skills.
#[tokio::test]
async fn run_skill_script_script_throws_includes_details_when_enabled_async() {
    assert!(!text_of_failure(false).await.contains("boom-script"));
    let text = text_of_failure(true).await;
    assert!(text.ends_with("Exception: boom-script"), "{text}");
}
