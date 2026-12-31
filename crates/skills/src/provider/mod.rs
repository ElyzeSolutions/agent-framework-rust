//! Gives an agent its skills.

mod approval;
mod gate;
mod preload;
mod prompt;
mod tools;

use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ContextProvider, Tool, Turn};

pub use approval::{approve_all_skill_tools, approve_reading_skills};
use gate::{Gate, Rule};
pub use preload::PreloadSkills;
use prompt::PromptTemplate;

use crate::{
    AggregatingSkillsSource, DeduplicatingSkillsSource, InMemorySkillsSource, Skill, SkillsSource,
    SkillsSourceContext,
};

/// The name of the tool that loads the text of a skill.
pub const LOAD_SKILL: &str = "load_skill";
/// The name of the tool that reads a resource of a skill.
pub const READ_SKILL_RESOURCE: &str = "read_skill_resource";
/// The name of the tool that runs a script of a skill.
pub const RUN_SKILL_SCRIPT: &str = "run_skill_script";
/// The key on the result of [`LOAD_SKILL`] and [`READ_SKILL_RESOURCE`] that holds the name of the skill. Compaction and saved
/// sessions use it. The model does not see it.
pub const SKILL_CONTEXT_NAME: &str = "_skill_context_name";

const DEFAULT_ID: &str = "agent_skills";

/// Gives an agent its skills: a short list in the instructions, and tools to load a skill, to read a resource and to run a script.
///
/// Each tool needs the approval of a person before each call, unless the program switches it off for this tool. A text of a skill
/// steers the agent, so load skills only from a place that you trust.
///
/// The approval of a script covers its name and its arguments. It does not cover the code: a script that changed after the question
/// runs in its new form.
///
/// ```
/// use agent_framework_skills::{InlineSkill, SkillFrontmatter, SkillsProvider};
///
/// let skill = InlineSkill::new(
///     SkillFrontmatter::new("release-notes", "How we write release notes.")?,
///     "Start with what changed for the user.",
/// );
/// let provider = SkillsProvider::new([skill]).load_without_approval();
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
pub struct SkillsProvider {
    id: String,
    source: Arc<dyn SkillsSource>,
    template: PromptTemplate,
    /// The tools that run without a person.
    free: Vec<&'static str>,
    has_scripts: bool,
    /// The tools that need a skill first.
    rules: Vec<Rule>,
}

impl SkillsProvider {
    /// A provider for a fixed list of skills. Of two skills with the same name it keeps the first one.
    pub fn new<S: Into<Arc<dyn Skill>>>(skills: impl IntoIterator<Item = S>) -> Self {
        let skills = InMemorySkillsSource::new(skills);
        Self::from_source(DeduplicatingSkillsSource::new(skills))
    }

    /// A provider for skills in folders. It reads them one time and keeps them for ever.
    ///
    /// For another life of the list, build the source yourself with [`from_source`](Self::from_source) and
    /// [`CachingSkillsSource`](crate::CachingSkillsSource).
    ///
    /// ```no_run
    /// use agent_framework_skills::{FileSkillsSource, SkillsProvider};
    ///
    /// let provider = SkillsProvider::from_files(FileSkillsSource::new(["skills"]));
    /// ```
    #[cfg(feature = "files")]
    #[must_use]
    pub fn from_files(files: crate::FileSkillsSource) -> Self {
        let files = crate::CachingSkillsSource::new(files);
        Self::from_source(DeduplicatingSkillsSource::new(files))
    }

    /// A provider for a source.
    ///
    /// The source is used as it is and is asked before each run. There is no hidden cache, because one shared list would show the
    /// skills of one person to another one. Add [`CachingSkillsSource`](crate::CachingSkillsSource) and
    /// [`DeduplicatingSkillsSource`] when you need them.
    pub fn from_source(source: impl SkillsSource + 'static) -> Self {
        Self {
            id: DEFAULT_ID.to_owned(),
            source: Arc::new(source),
            template: PromptTemplate::default(),
            free: Vec::new(),
            has_scripts: true,
            rules: Vec::new(),
        }
    }

    /// Adds the skills of another source behind the ones that are there. Of two skills with the same name it keeps the first one.
    #[must_use]
    pub fn with_more_skills(mut self, more: impl SkillsSource + 'static) -> Self {
        let both = AggregatingSkillsSource::new().with(self.source).with(more);
        self.source = Arc::new(DeduplicatingSkillsSource::new(both));
        self
    }

    /// The source of the skills, for example to name them on a public card.
    #[must_use]
    pub fn source(&self) -> Arc<dyn SkillsSource> {
        Arc::clone(&self.source)
    }

    /// Sets the id, for an agent with two providers of skills. An empty text gives the usual id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        let id = id.into();
        self.id = if id.is_empty() {
            DEFAULT_ID.to_owned()
        } else {
            id
        };
        self
    }

    /// Sets the text around the list of skills.
    ///
    /// `{skills}` is the place of the list and is required. `{resource_instructions}` and `{runner_instructions}` are the places of the
    /// hints for the two other tools. Write `{{` and `}}` for braces.
    ///
    /// # Errors
    ///
    /// The template has no `{skills}`, or another place, or a single brace.
    pub fn with_template(mut self, template: &str) -> Result<Self> {
        self.template = PromptTemplate::parse(template)?;
        Ok(self)
    }

    /// The model can load a skill without a person.
    #[must_use]
    pub fn load_without_approval(mut self) -> Self {
        self.free.push(LOAD_SKILL);
        self
    }

    /// The model can read a resource without a person.
    #[must_use]
    pub fn read_without_approval(mut self) -> Self {
        self.free.push(READ_SKILL_RESOURCE);
        self
    }

    /// The model can run a script without a person. A script can change data, so think before you use it.
    #[must_use]
    pub fn run_without_approval(mut self) -> Self {
        self.free.push(RUN_SKILL_SCRIPT);
        self
    }

    /// Leaves out the tool that runs scripts, and its hint. Use it for a program that has no script.
    #[must_use]
    pub fn without_scripts(mut self) -> Self {
        self.has_scripts = false;
        self
    }

    /// These tools need this skill: the model can call them only when the instructions of the skill are in the request.
    ///
    /// If not, the tool does not run, no person is asked about the call, and the model reads that it must load the skill first. A run that does not have the skill has no
    /// such rule. A tool with several rules needs all its skills.
    ///
    /// This is help for the model and no check of a permission. A call that a person approved runs in each case.
    #[must_use]
    pub fn require_skill<T: Into<String>>(
        mut self,
        skill: &str,
        tools: impl IntoIterator<Item = T>,
    ) -> Self {
        let rules = tools.into_iter().map(|tool| Rule {
            tool: tool.into(),
            skill: skill.to_owned(),
        });
        self.rules.extend(rules);
        self
    }

    fn tools(&self, skills: &tools::Skills) -> Vec<Tool> {
        let mut tools = vec![
            tools::load_skill(skills),
            tools::read_skill_resource(skills),
        ];
        if self.has_scripts {
            tools.push(tools::run_skill_script(skills));
        }
        let approve = |tool: Tool| {
            if self.free.contains(&tool.name()) {
                tool
            } else {
                tool.needs_approval()
            }
        };
        tools.into_iter().map(approve).collect()
    }
}

impl ContextProvider for SkillsProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::SKILLS_PROVIDER);
        Box::pin(async move {
            let context = SkillsSourceContext {
                agent: turn.agent.clone(),
                session: Some(turn.session.clone()),
                values: turn.values.clone(),
            };
            let skills = self.source.skills(&context).await?;
            if skills.is_empty() {
                return Ok(());
            }
            turn.add_instructions(self.template.fill(&skills, self.has_scripts));
            preload::preload(&self.id, &skills, turn).await;
            if let Some(gate) = Gate::new(&self.rules, &skills, preload::loaded_in(turn)) {
                turn.add_chat_middleware(gate.clone());
                turn.add_tool_gate(gate);
            }
            for tool in self.tools(&skills.into()) {
                turn.add_tool(tool);
            }
            Ok(())
        })
    }
}
