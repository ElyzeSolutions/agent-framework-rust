//! An agent with all parts of the harness.

mod build;
mod texts;

use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_agent::ChatAgentBuilder;
use agent_framework_core::transcript::Tokenizer;
use agent_framework_core::{Agent, ChatClient, CompactionStrategy, ContextProvider, History, Tool};
use agent_framework_skills::SkillsProvider;

use crate::files::FileStore;
use crate::{
    AgentLoop, BackgroundAgentsProvider, FileAccessProvider, FileMemoryProvider, ModeProvider,
    TodoProvider, ToolApproval,
};

pub use build::TELEMETRY_PROVIDER;
pub use texts::DEFAULT_INSTRUCTIONS;

/// Makes a [`ChatAgent`](agent_framework_agent::ChatAgent) with all parts that a long task needs.
///
/// | Part | Without a word of the program |
/// | --- | --- |
/// | Instructions for good work with tools | on |
/// | History | in the session, saved after each model call |
/// | Compaction | on when both token limits are there |
/// | Todo list, modes | on |
/// | Notes in files | on, in the folder `agent-file-memory` of the working directory |
/// | Search on the web | on when the client has it |
/// | Approvals that count for several calls | on, so each run needs a session |
/// | Files, skills, other agents, a shell, a loop | off |
///
/// The search on the web sends words of the conversation to the service of the search. Switch it off with
/// [`without_web_search`](Self::without_web_search) when they must not go there.
///
/// Everything that an agent has without the harness comes through [`agent`](Self::agent).
///
/// ```
/// use agent_framework_core::ChatClient;
/// use agent_framework_core::types::Result;
/// use agent_framework_harness::HarnessBuilder;
///
/// # fn example(client: impl ChatClient + 'static) -> Result<()> {
/// let agent = HarnessBuilder::new(client)
///     .max_context_window_tokens(200_000)
///     .max_output_tokens(32_000)
///     .agent(|agent| agent.name("researcher").instructions("Focus on academic sources."))
///     .build()?;
/// # drop(agent);
/// # Ok(())
/// # }
/// ```
#[must_use = "`build` makes the agent"]
pub struct HarnessBuilder {
    client: Arc<dyn ChatClient>,
    instructions: String,
    changes: Vec<Change>,
    context_window: Option<u64>,
    output: Option<u32>,
    compaction: Phases,
    history: Option<History>,
    todo: Option<TodoProvider>,
    modes: Option<ModeProvider>,
    file_memory: Memory,
    file_access: Option<FileAccessProvider>,
    skills: Option<SkillsProvider>,
    skill_paths: Vec<PathBuf>,
    background: Background,
    shell: Option<(Tool, Arc<dyn ContextProvider>)>,
    has_web_search: bool,
    approvals: Option<ToolApproval>,
    agent_loop: Option<AgentLoop>,
}

type Change = Box<dyn FnOnce(ChatAgentBuilder) -> ChatAgentBuilder + Send>;

/// How the conversation becomes smaller.
#[derive(Default)]
struct Phases {
    is_off: bool,
    before: Option<Arc<dyn CompactionStrategy>>,
    after: Option<Arc<dyn CompactionStrategy>>,
    tokenizer: Option<Arc<dyn Tokenizer>>,
}

/// Where the notes of the model are.
enum Memory {
    Off,
    InWorkingDirectory,
    Provider(FileMemoryProvider),
}

/// Agents that work while this one goes on.
enum Background {
    Agents(Vec<Arc<dyn Agent>>),
    Provider(BackgroundAgentsProvider),
}

impl HarnessBuilder {
    /// Starts with all parts that are on without a word of the program.
    pub fn new(client: impl ChatClient + 'static) -> Self {
        Self::with_client(Arc::new(client))
    }

    /// The same for a client that other parts use too.
    pub fn with_client(client: Arc<dyn ChatClient>) -> Self {
        Self {
            client,
            instructions: DEFAULT_INSTRUCTIONS.to_owned(),
            changes: Vec::new(),
            context_window: None,
            output: None,
            compaction: Phases::default(),
            history: None,
            todo: Some(TodoProvider::new()),
            modes: Some(ModeProvider::new()),
            file_memory: Memory::InWorkingDirectory,
            file_access: None,
            skills: None,
            skill_paths: Vec::new(),
            background: Background::Agents(Vec::new()),
            shell: None,
            has_web_search: true,
            approvals: Some(ToolApproval::new()),
            agent_loop: None,
        }
    }

    /// Changes the agent itself: its name, its instructions, its tools, its options, its limits, and more.
    ///
    /// What comes from here stands behind the parts of the harness: instructions, tools and context providers come after them, and
    /// middleware is inside of the approvals and of the loop. An option from here wins. The history is always saved after each
    /// model call.
    ///
    /// Do not call [`replace_middleware`](ChatAgentBuilder::replace_middleware) here: it also takes the approvals and the loop of the
    /// harness away. Use [`middleware`](ChatAgentBuilder::middleware), which adds yours.
    pub fn agent(
        mut self,
        change: impl FnOnce(ChatAgentBuilder) -> ChatAgentBuilder + Send + 'static,
    ) -> Self {
        self.changes.push(Box::new(change));
        self
    }

    /// Takes these general rules in the place of [`DEFAULT_INSTRUCTIONS`]. An empty text leaves them out. What this one agent does
    /// belongs into the instructions of the [`agent`](Self::agent).
    pub fn harness_instructions(mut self, text: impl Into<String>) -> Self {
        self.instructions = text.into();
        self
    }

    /// Says how many tokens the model can see. Together with [`max_output_tokens`](Self::max_output_tokens), a long conversation
    /// becomes smaller by itself.
    pub fn max_context_window_tokens(mut self, tokens: u64) -> Self {
        self.context_window = Some(tokens);
        self
    }

    /// Says how many tokens an answer can have. It is also the option `max_tokens`, when the agent does not set it.
    pub fn max_output_tokens(mut self, tokens: u32) -> Self {
        self.output = Some(tokens);
        self
    }

    /// Makes each request to the model smaller with this strategy. What is stored stays as it is.
    pub fn compact_requests(mut self, strategy: Arc<dyn CompactionStrategy>) -> Self {
        self.compaction.before = Some(strategy);
        self
    }

    /// Makes the stored history smaller with this strategy, after each run.
    pub fn compact_history(mut self, strategy: Arc<dyn CompactionStrategy>) -> Self {
        self.compaction.after = Some(strategy);
        self
    }

    /// Counts the tokens for the compaction. Without it, the numbers are an estimate.
    pub fn tokenizer(mut self, tokenizer: Arc<dyn Tokenizer>) -> Self {
        self.compaction.tokenizer = Some(tokenizer);
        self
    }

    /// Nothing becomes smaller, also with token limits or a strategy.
    pub fn without_compaction(mut self) -> Self {
        self.compaction.is_off = true;
        self
    }

    /// Keeps the conversations in this history.
    pub fn history(mut self, history: History) -> Self {
        self.history = Some(history);
        self
    }

    /// Takes this todo list, for example with a store of its own.
    pub fn todo(mut self, provider: TodoProvider) -> Self {
        self.todo = Some(provider);
        self
    }

    /// Leaves out the todo list.
    pub fn without_todo(mut self) -> Self {
        self.todo = None;
        self
    }

    /// Takes these modes in the place of `plan` and `execute`.
    pub fn modes(mut self, provider: ModeProvider) -> Self {
        self.modes = Some(provider);
        self
    }

    /// Leaves out the modes.
    pub fn without_modes(mut self) -> Self {
        self.modes = None;
        self
    }

    /// Keeps the notes of the model in this store.
    pub fn file_memory_store(self, store: Arc<dyn FileStore>) -> Self {
        self.file_memory(FileMemoryProvider::new(store))
    }

    /// Takes these notes, for example with a scope of their own.
    pub fn file_memory(mut self, provider: FileMemoryProvider) -> Self {
        self.file_memory = Memory::Provider(provider);
        self
    }

    /// Leaves out the notes.
    pub fn without_file_memory(mut self) -> Self {
        self.file_memory = Memory::Off;
        self
    }

    /// Gives the model files that sessions can share. A person approves each call, unless the provider says otherwise.
    pub fn file_access(mut self, provider: FileAccessProvider) -> Self {
        self.file_access = Some(provider);
        self
    }

    /// Gives the model skills. Their text goes to the model as instructions, so take them only from places that you trust.
    pub fn skills(mut self, provider: SkillsProvider) -> Self {
        self.skills = Some(provider);
        self
    }

    /// Gives the model the skills in these folders too, behind the ones of [`skills`](Self::skills).
    pub fn skills_from<P: Into<PathBuf>>(mut self, folders: impl IntoIterator<Item = P>) -> Self {
        self.skill_paths.extend(folders.into_iter().map(Into::into));
        self
    }

    /// Gives the model other agents that work while it goes on. Each one needs a name. No agent: nothing is added.
    ///
    /// These agents read what the model writes, and the model reads what they answer. So take only agents that you trust.
    pub fn background_agents(mut self, agents: impl IntoIterator<Item = Arc<dyn Agent>>) -> Self {
        self.background = Background::Agents(agents.into_iter().collect());
        self
    }

    /// The same with settings, for example another longest wait.
    pub fn background(mut self, provider: BackgroundAgentsProvider) -> Self {
        self.background = Background::Provider(provider);
        self
    }

    /// Gives the model a shell, when its service has one. `about` tells the model about the place where the commands run, for example
    /// a `ShellEnvironmentProvider`. The program starts the shell and ends it.
    pub fn shell(mut self, tool: Tool, about: impl ContextProvider + 'static) -> Self {
        self.shell = Some((tool, Arc::new(about)));
        self
    }

    /// Leaves out the search on the web.
    pub fn without_web_search(mut self) -> Self {
        self.has_web_search = false;
        self
    }

    /// Takes these approvals, for example with rules that approve calls without a person.
    pub fn approvals(mut self, approvals: ToolApproval) -> Self {
        self.approvals = Some(approvals);
        self
    }

    /// Each approval counts for one call only. A tool that needs an approval still asks a person.
    pub fn without_standing_approvals(mut self) -> Self {
        self.approvals = None;
        self
    }

    /// Runs the agent again until its work is done. Each round is a complete run with its approvals, and a question to a person ends
    /// the loop.
    pub fn agent_loop(mut self, agent_loop: AgentLoop) -> Self {
        self.agent_loop = Some(agent_loop);
        self
    }
}
