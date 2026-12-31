//! Puts the parts together, in the order in which they must work.

use std::sync::Arc;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder, SessionHistory};
use agent_framework_compaction::{CompactionProvider, ContextWindowCompactionStrategy};
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{
    AgentContext, ChatOptions, Compaction, CompactionStrategy, ContextProvider, History,
    Middleware, MiddlewareFuture, MiddlewareSet, Next, Tool,
};
use agent_framework_skills::{
    CachingSkillsSource, DeduplicatingSkillsSource, FileSkillsSource, SkillsProvider,
};

use super::{Background, HarnessBuilder, Memory};
use crate::files::DiskFileStore;
use crate::{BackgroundAgentsProvider, FileMemoryProvider};

/// The name of the provider in the telemetry of an agent of the harness.
pub const TELEMETRY_PROVIDER: &str = "microsoft.agent_framework.harness";

/// The folder of the notes, in the working directory.
const MEMORY_FOLDER: &str = "agent-file-memory";

impl HarnessBuilder {
    /// Makes the agent.
    ///
    /// # Errors
    ///
    /// The settings do not fit together: a token limit makes no sense, the loop cannot work, an agent for the background has no name,
    /// two parts have the same id or the same tool, or the program has no working directory for its notes.
    pub fn build(mut self) -> Result<ChatAgent> {
        self.check_tokens()?;
        let shell = self.take_shell()?;
        let (shell_tool, about_shell) = shell.unzip();
        let search = self.web_search();

        let mut agent = ChatAgent::builder_with(Arc::clone(&self.client))
            .telemetry_provider(TELEMETRY_PROVIDER)
            .tools(Vec::from_iter(search.into_iter().chain(shell_tool)))
            .middleware(self.middleware()?)
            .options(&ChatOptions {
                max_tokens: self.output,
                ..ChatOptions::default()
            });
        agent = self.compaction_and_providers(agent, about_shell)?;
        for change in self.changes {
            agent = change(agent);
        }
        if !self.instructions.trim().is_empty() {
            agent = agent.instructions_first(&self.instructions);
        }
        agent.save_each_call(true).build()
    }

    fn check_tokens(&self) -> Result<()> {
        let refuse = |text| Err(Error::new(ErrorKind::InvalidValue, text));
        if self.context_window == Some(0) {
            return refuse("max_context_window_tokens must be positive.");
        }
        if self.output == Some(0) {
            return refuse("max_output_tokens must be positive.");
        }
        match (self.context_window, self.output) {
            (Some(window), Some(output)) if u64::from(output) >= window => {
                refuse("max_output_tokens must be less than max_context_window_tokens.")
            }
            _ => Ok(()),
        }
    }

    /// The outermost comes first: a round of the loop is a complete run with its approvals.
    fn middleware(&mut self) -> Result<MiddlewareSet> {
        let mut set = MiddlewareSet::new().with_agent(Mark);
        if let Some(agent_loop) = self.agent_loop.take() {
            agent_loop.check()?;
            set = set.with_agent(agent_loop);
        }
        if let Some(approvals) = self.approvals.take() {
            set = set.with_agent(approvals);
        }
        Ok(set)
    }

    fn web_search(&self) -> Option<Tool> {
        if !self.has_web_search {
            return None;
        }
        let tool = self.client.web_search_tool();
        if tool.is_none() {
            tracing::warn!(
                provider = %self.client.info().provider,
                "The client has no search on the web, so the agent works without it. `without_web_search` switches this message off."
            );
        }
        tool
    }

    /// Without the tool, the text about the shell has no use.
    fn take_shell(&mut self) -> Result<Option<(Tool, Arc<dyn ContextProvider>)>> {
        let Some((tool, about)) = self.shell.take() else {
            return Ok(None);
        };
        let tool = self.client.shell_tool(tool)?;
        if tool.is_none() {
            tracing::warn!(
                provider = %self.client.info().provider,
                "The client has no shell, so the agent works without it."
            );
        }
        Ok(tool.map(|tool| (tool, about)))
    }

    /// The strategies for each request and for the stored history. The strategy of the program wins, and the usual one needs both
    /// token limits.
    fn strategies(&mut self) -> Result<[Option<Arc<dyn CompactionStrategy>>; 2]> {
        if self.compaction.is_off {
            return Ok([None, None]);
        }
        let usual: Option<Arc<dyn CompactionStrategy>> = match (self.context_window, self.output) {
            (Some(window), Some(output)) => {
                let strategy = ContextWindowCompactionStrategy::new(window, output.into())?;
                Some(match &self.compaction.tokenizer {
                    Some(tokenizer) => Arc::new(strategy.with_tokenizer(Arc::clone(tokenizer))),
                    None => Arc::new(strategy),
                })
            }
            _ => None,
        };
        let before = self.compaction.before.take().or_else(|| usual.clone());
        Ok([before, self.compaction.after.take().or(usual)])
    }

    /// The history comes first, so the others see its messages, and the ones of the program come last.
    fn compaction_and_providers(
        &mut self,
        mut agent: ChatAgentBuilder,
        about_shell: Option<Arc<dyn ContextProvider>>,
    ) -> Result<ChatAgentBuilder> {
        let history = self.history.take();
        let history = history.unwrap_or_else(|| History::new(SessionHistory::new()));
        let history_id = history.id().to_owned();
        agent = agent.provider(history);

        let [before, after] = self.strategies()?;
        let tokenizer = self.compaction.tokenizer.take();
        if let Some(after) = after {
            let mut provider = CompactionProvider::new()
                .with_after(after)
                .with_history_id(history_id);
            if let Some(tokenizer) = &tokenizer {
                provider = provider.with_tokenizer(Arc::clone(tokenizer));
            }
            agent = agent.provider(provider);
        }
        // Not in the provider: the history is saved after each call, so a provider never sees the conversation before a request.
        agent = agent.compaction(Compaction {
            strategy: before,
            tokenizer,
        });

        if let Some(todo) = self.todo.take() {
            agent = agent.provider(todo);
        }
        if let Some(modes) = self.modes.take() {
            agent = agent.provider(modes);
        }
        if let Some(memory) = self.take_file_memory()? {
            agent = agent.provider(memory);
        }
        if let Some(files) = self.file_access.take() {
            agent = agent.provider(files);
        }
        if let Some(skills) = self.take_skills() {
            agent = agent.provider(skills);
        }
        if let Some(background) = self.take_background()? {
            agent = agent.provider(background);
        }
        if let Some(about) = about_shell {
            agent = agent.shared_provider(about);
        }
        Ok(agent)
    }

    fn take_file_memory(&mut self) -> Result<Option<FileMemoryProvider>> {
        match std::mem::replace(&mut self.file_memory, Memory::Off) {
            Memory::Off => Ok(None),
            Memory::Provider(provider) => Ok(Some(provider)),
            Memory::InWorkingDirectory => {
                let store = DiskFileStore::new(MEMORY_FOLDER)
                    .map_err(|error| Error::new(ErrorKind::InvalidValue, error.to_string()))?;
                Ok(Some(FileMemoryProvider::new(Arc::new(store))))
            }
        }
    }

    /// One provider for both: two would give the model two tools with one name.
    fn take_skills(&mut self) -> Option<SkillsProvider> {
        let given = self.skills.take();
        if self.skill_paths.is_empty() {
            return given;
        }
        let files = FileSkillsSource::new(std::mem::take(&mut self.skill_paths));
        Some(match given {
            Some(given) => given.with_more_skills(DeduplicatingSkillsSource::new(
                CachingSkillsSource::new(files),
            )),
            None => SkillsProvider::from_files(files),
        })
    }

    fn take_background(&mut self) -> Result<Option<BackgroundAgentsProvider>> {
        match std::mem::replace(&mut self.background, Background::Agents(Vec::new())) {
            Background::Agents(agents) if agents.is_empty() => Ok(None),
            Background::Agents(agents) => BackgroundAgentsProvider::new(agents).map(Some),
            Background::Provider(provider) => Ok(Some(provider)),
        }
    }
}

/// Tells the telemetry that an agent of the harness ran.
struct Mark;

impl Middleware<AgentContext> for Mark {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            mark_feature_used(features::HARNESS_AGENT);
            next.run(context).await
        })
    }
}
