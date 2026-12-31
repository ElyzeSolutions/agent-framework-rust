//! `FeatureUsageActivationTests.cs`

use std::sync::Arc;

use agent_framework_agent::{MemorySessionStore, SessionHistory};
use agent_framework_compaction::CompactionProvider;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::{ContextProvider, HistoryStore, Session, Turn};
use agent_framework_harness::files::MemoryFileStore;
use agent_framework_harness::{FileAccessProvider, ModeProvider, TodoProvider};
use agent_framework_skills::{
    FileSkillsSource, InMemorySkillsSource, InlineSkill, SkillFrontmatter, SkillsProvider,
    SkillsSource, SkillsSourceContext,
};

use crate::background::{Worker, provider};

fn skills() -> InMemorySkillsSource {
    let facts = SkillFrontmatter::new("inline", "Inline skill.").unwrap();
    InMemorySkillsSource::new([InlineSkill::new(facts, "Instructions.")])
}

/// The token after one run with this provider.
async fn token_of(provider: impl ContextProvider) -> String {
    let process = FreshProcess::start();
    let mut turn = Turn::default();
    turn.session = Session::with_id("s");
    provider.before_run(&mut turn).await.unwrap();
    process.token().unwrap_or_default()
}

fn bit(feature: u8) -> String {
    format!("v1.{:x}", 1_u128 << feature)
}

#[test]
fn construction_does_not_activate_core_features() {
    let process = FreshProcess::start();
    let _ = SessionHistory::new();
    let _ = MemorySessionStore::new();
    let _ = FileAccessProvider::new(Arc::new(MemoryFileStore::new()));
    let _ = SkillsProvider::from_source(skills());
    let _ = CompactionProvider::new();
    let _ = TodoProvider::new();
    let _ = ModeProvider::default();
    let _ = provider(&[&Worker::new("background")]);
    let _ = FileSkillsSource::new(["missing"]);
    assert_eq!(process.token(), None);
}

/// The numbers are the ones of Python.
#[tokio::test]
async fn core_providers_activate_their_assigned_features_async() {
    let files = Arc::new(MemoryFileStore::new());
    assert_eq!(token_of(FileAccessProvider::new(files)).await, bit(7));
    assert_eq!(token_of(CompactionProvider::new()).await, bit(8));
    assert_eq!(token_of(TodoProvider::new()).await, bit(9));
    assert_eq!(token_of(ModeProvider::default()).await, bit(10));
    let background = provider(&[&Worker::new("background")]);
    assert_eq!(token_of(background).await, bit(11));
    // The provider reads a source, so there are two bits: 6 and 15.
    let both = format!("v1.{:x}", 1 << 6 | 1 << 15);
    assert_eq!(token_of(SkillsProvider::from_source(skills())).await, both);

    let process = FreshProcess::start();
    let session = Session::with_id("s");
    SessionHistory::new().load(&session).await.unwrap();
    assert_eq!(process.token(), Some(bit(12)));
}

/// A single skill has no number in the list of Python.
#[tokio::test]
async fn skill_sources_and_programmatic_skills_activate_on_load_or_use_async() {
    let sources: [(Box<dyn SkillsSource>, u8); 2] = [
        (Box::new(FileSkillsSource::new(["missing"])), 14),
        (Box::new(skills()), 15),
    ];
    for (source, feature) in sources {
        let process = FreshProcess::start();
        let context = SkillsSourceContext::default();
        source.skills(&context).await.unwrap();
        assert_eq!(process.token(), Some(bit(feature)));
    }
}
