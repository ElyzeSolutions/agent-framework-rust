//! Gives the model the files and the tools for them.

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::files::safe_name;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, FunctionCall, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Tool, Turn};

use super::texts::{INSTRUCTIONS, SCOPED};
use super::workspace::Workspace;
use crate::files::FileStore;

/// All folders of sessions and scopes are in this one. So they never meet a folder of file memory in the same store.
const WORKSPACES: &str = "~access-";

/// Lets the model work with files.
///
/// The tools [`READ_TOOLS`](Self::READ_TOOLS) read, and [`WRITE_TOOLS`](Self::WRITE_TOOLS) change files. The model can call them at
/// the same time: changes in one directory go one after the other, also when several providers of the process share the store.
///
/// ```
/// use std::sync::Arc;
///
/// use agent_framework_harness::FileAccessProvider;
/// use agent_framework_harness::files::DiskFileStore;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let reports = Arc::new(DiskFileStore::new("reports")?);
/// let all_can_read = FileAccessProvider::new(reports).without_write_tools().without_read_approval();
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct FileAccessProvider {
    id: Arc<str>,
    store: Arc<dyn FileStore>,
    instructions: Option<Arc<str>>,
    /// It ends with `_` when it is not empty.
    prefix: Arc<str>,
    scope: Option<Arc<str>>,
    is_session_scoped: bool,
    read: Access,
    write: Access,
}

/// How the model can use some tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    WithApproval,
    Free,
    Hidden,
}

impl fmt::Debug for FileAccessProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("FileAccessProvider");
        debug.field("id", &self.id).field("prefix", &self.prefix);
        debug.finish_non_exhaustive()
    }
}

impl FileAccessProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "file_access";
    /// The tools that only read, without a prefix.
    pub const READ_TOOLS: [&'static str; 4] = [
        "file_access_read",
        "file_access_read_lines",
        "file_access_ls",
        "file_access_grep",
    ];
    /// The tools that change files, without a prefix.
    pub const WRITE_TOOLS: [&'static str; 4] = [
        "file_access_write",
        "file_access_delete",
        "file_access_replace",
        "file_access_replace_lines",
    ];

    /// A provider with all tools. All sessions share the files, and each call needs an approval.
    #[must_use]
    pub fn new(store: Arc<dyn FileStore>) -> Self {
        Self {
            id: Self::ID.into(),
            store,
            instructions: None,
            prefix: "".into(),
            scope: None,
            is_session_scoped: false,
            read: Access::WithApproval,
            write: Access::WithApproval,
        }
    }

    /// Sets the id. An agent with two providers needs two ids, and a [prefix](Self::with_tool_prefix).
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// Sets the instructions. An empty text keeps the usual ones.
    #[must_use]
    pub fn with_instructions(mut self, instructions: &str) -> Self {
        self.instructions = (!instructions.is_empty()).then(|| instructions.into());
        self
    }

    /// Puts a word before the names of the tools: `docs` gives `docs_file_access_read`. An empty one changes nothing.
    ///
    /// The usual instructions then have the new names too.
    #[must_use]
    pub fn with_tool_prefix(mut self, prefix: &str) -> Self {
        self.prefix = match prefix {
            "" => "".into(),
            prefix => format!("{prefix}_").into(),
        };
        self
    }

    /// Gives each session a folder of its own. No tool can leave it.
    #[must_use]
    pub fn session_scoped(mut self) -> Self {
        self.is_session_scoped = true;
        self
    }

    /// Gives all sessions with this scope one folder, for example for a user or a tenant. No tool can leave it.
    ///
    /// The scope can be any text: two different ones never share a folder. An empty one changes nothing.
    #[must_use]
    pub fn with_scope(mut self, scope: &str) -> Self {
        self.scope = (!scope.is_empty()).then(|| scope.into());
        self
    }

    /// Hides the tools that change files.
    #[must_use]
    pub fn without_write_tools(mut self) -> Self {
        self.write = Access::Hidden;
        self
    }

    /// Lets the model read files without an approval.
    #[must_use]
    pub fn without_read_approval(mut self) -> Self {
        self.read = Access::Free;
        self
    }

    /// Lets the model change files without an approval.
    #[must_use]
    pub fn without_write_approval(mut self) -> Self {
        // Hidden tools stay hidden.
        if self.write == Access::WithApproval {
            self.write = Access::Free;
        }
        self
    }

    /// The text for the model, without the part about the folder of a session.
    #[must_use]
    pub fn instructions(&self) -> Arc<str> {
        if let Some(own) = &self.instructions {
            return Arc::clone(own);
        }
        let name = format!("{}file_access_", self.prefix);
        INSTRUCTIONS.replace("file_access_", &name).into()
    }

    /// A rule that approves the calls of this provider that only read.
    ///
    /// It looks at the name only. So no other tool of the agent can have such a name, for example one of an MCP server, or it runs
    /// without an approval too. A tool that runs at the provider of the model is never approved.
    pub fn read_rule(&self) -> impl Fn(&FunctionCall) -> bool + Clone + Send + Sync + use<> {
        self.rule(Self::READ_TOOLS.to_vec())
    }

    /// The same for all calls of this provider, also for the ones that change files.
    pub fn all_rule(&self) -> impl Fn(&FunctionCall) -> bool + Clone + Send + Sync + use<> {
        self.rule([Self::READ_TOOLS, Self::WRITE_TOOLS].concat())
    }

    fn rule(
        &self,
        names: Vec<&'static str>,
    ) -> impl Fn(&FunctionCall) -> bool + Clone + Send + Sync + use<> {
        let prefix = Arc::clone(&self.prefix);
        move |call| {
            let name = call.name.strip_prefix(&*prefix);
            !call.hosted && name.is_some_and(|name| names.contains(&name))
        }
    }

    /// The folder for a run. An empty one is the whole store.
    fn folder(&self, session_id: &str) -> Result<String> {
        if !self.is_session_scoped && self.scope.is_none() {
            return Ok(String::new());
        }
        let key = self.scope.as_deref().unwrap_or(session_id);
        if key.is_empty() {
            // The whole store has the files of all other sessions.
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "FileAccessProvider session-scoped mode requires a scope: set one, or run with a session that has an id. Without \
                 one, files cannot be isolated from other sessions.",
            ));
        }
        Ok(format!("{WORKSPACES}/{}", safe_name(key, WORKSPACES)))
    }

    fn tools(&self, workspace: &Workspace) -> impl Iterator<Item = Tool> {
        let read = workspace.read_tools(&self.prefix).into_iter();
        let write = workspace.write_tools(&self.prefix).into_iter();
        let read = read.map(|tool| (tool, self.read));
        let all = read.chain(write.map(|tool| (tool, self.write)));
        all.filter_map(|(tool, access)| match access {
            Access::WithApproval => Some(tool.needs_approval()),
            Access::Free => Some(tool),
            Access::Hidden => None,
        })
    }
}

impl ContextProvider for FileAccessProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::FILE_ACCESS_PROVIDER);
        Box::pin(async move {
            let folder = self.folder(turn.session.id())?;
            let mut instructions = self.instructions();
            if !folder.is_empty() {
                self.store.create_directory(&folder).await?;
                instructions = format!("{instructions}{SCOPED}").into();
            }
            turn.add_instructions(&*instructions);
            let workspace = Workspace::new(Arc::clone(&self.store), folder);
            for tool in self.tools(&workspace) {
                turn.add_tool(tool);
            }
            Ok(())
        })
    }
}
