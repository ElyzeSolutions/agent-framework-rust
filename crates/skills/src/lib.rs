//! Skills of Agent Framework for Rust.
//!
//! A [`Skill`] is knowledge for one kind of task: instructions, documents and scripts. The model first sees only a list of names and
//! descriptions. It loads the instructions of a skill when a task needs them, so many skills cost few tokens.
//!
//! - [`InlineSkill`]: a skill in code.
//! - `FileSkillsSource`: skills in folders with a `SKILL.md` (feature `files`, on by default).
//! - [`SkillsSource`]: where the skills of a run come from.
//! - [`SkillsProvider`]: gives the skills to an agent.
//! - [`PreloadSkills`]: puts the text of a skill into a run before the first call of the model.
//! - [`LoadedSkillsLimit`]: hides old texts of skills in a long conversation.

#[cfg(feature = "files")]
mod file;
mod frontmatter;
mod inline;
mod limit;
mod loaded;
mod members;
mod provider;
mod resource;
mod script;
mod skill;
mod source;
mod text;

#[cfg(feature = "files")]
pub use file::{FileScriptCall, FileSkill, FileSkillScript, FileSkillsSource, SkillScriptRunner};
pub use frontmatter::SkillFrontmatter;
pub use inline::InlineSkill;
pub use limit::LoadedSkillsLimit;
pub use loaded::loaded_skills;
pub use members::SkillMembers;
pub use provider::{
    LOAD_SKILL, PreloadSkills, READ_SKILL_RESOURCE, RUN_SKILL_SCRIPT, SKILL_CONTEXT_NAME,
    SkillsProvider, approve_all_skill_tools, approve_reading_skills,
};
pub use resource::{InlineSkillResource, SkillResource};
pub use script::{ArgumentParser, InlineSkillScript, SkillScript};
pub use skill::Skill;
pub use source::{
    AggregatingSkillsSource, CachingSkillsSource, DeduplicatingSkillsSource, FilteringSkillsSource,
    InMemorySkillsSource, SkillsCacheLimits, SkillsSource, SkillsSourceContext,
};
pub use text::skill_text;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
