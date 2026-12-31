//! The number of each feature in the token of [`mark_feature_used`](super::mark_feature_used).
//!
//! The numbers are the ones of the list of Python, so one decoder can read both. A number never changes its meaning.

macro_rules! features {
    ($($(#[$doc:meta])* $name:ident = $number:literal, $id:literal;)*) => {
        $($(#[$doc])* pub const $name: u8 = $number;)*

        /// All features that this version can mark, with their names in the public list.
        pub const ALL: &[(u8, &str)] = &[$(($name, $id)),*];
    };
}

features! {
    /// An agent of the framework ran.
    AGENT = 0, "core.agent";
    /// An agent with the parts of the harness ran.
    HARNESS_AGENT = 1, "core.harness_agent";
    /// A program built a workflow of its own.
    WORKFLOW = 2, "core.workflow";
    /// A program used the tools or the prompts of an MCP server.
    MCP = 3, "core.mcp";
    /// The middleware for approvals of tools took part in a run.
    TOOL_APPROVAL = 4, "core.tool_approval";
    /// A provider for skills took part in a run.
    SKILLS_PROVIDER = 6, "core.skills_provider";
    /// A provider for file access took part in a run.
    FILE_ACCESS_PROVIDER = 7, "core.file_access_provider";
    /// The provider for compaction took part in a run.
    COMPACTION_PROVIDER = 8, "core.compaction_provider";
    /// The provider for a list of tasks took part in a run.
    TODO_PROVIDER = 9, "core.todo_provider";
    /// The provider for the mode of an agent took part in a run.
    AGENT_MODE_PROVIDER = 10, "core.agent_mode_provider";
    /// The provider for background agents took part in a run.
    BACKGROUND_AGENTS_PROVIDER = 11, "core.background_agents_provider";
    /// A history in the session was read or written.
    IN_MEMORY_HISTORY_PROVIDER = 12, "core.in_memory_history_provider";
    /// A history in files was read or written.
    FILE_HISTORY_PROVIDER = 13, "core.file_history_provider";
    /// Skills came from a folder.
    FILE_SKILLS_SOURCE = 14, "core.file_skills_source";
    /// Skills came from the program.
    IN_MEMORY_SKILLS_SOURCE = 15, "core.in_memory_skills_source";
    /// Skills came from an MCP server.
    MCP_SKILLS_SOURCE = 16, "core.mcp_skills_source";
    /// A session store was used.
    SESSION_STORE = 17, "core.session_store";
    /// A program built the middleware of the agent hooks.
    AGENT_HOOKS = 18, "core.agent_hooks";
    /// A collection of a vector store was used.
    VECTOR_STORES = 19, "core.vector_stores";
    /// A history in a vector store was read or written.
    VECTOR_STORE_HISTORY_PROVIDER = 20, "core.vector_store_history_provider";
    /// A provider that searches a vector collection took part in a run.
    VECTOR_COLLECTION_CONTEXT_PROVIDER = 21, "core.vector_collection_context_provider";
    /// A sequential orchestration was built.
    ORCHESTRATION_SEQUENTIAL = 32, "orchestration.sequential";
    /// A concurrent orchestration was built.
    ORCHESTRATION_CONCURRENT = 33, "orchestration.concurrent";
    /// A group chat was built.
    ORCHESTRATION_GROUP_CHAT = 34, "orchestration.group_chat";
    /// A Magentic team was built.
    ORCHESTRATION_MAGENTIC = 35, "orchestration.magentic";
    /// A team with handoffs was built.
    ORCHESTRATION_HANDOFF = 36, "orchestration.handoff";
    /// A client for the models of Microsoft Foundry sent a request.
    FOUNDRY_CHAT_CLIENT = 48, "foundry.chat_client";
    /// A client for an agent of Microsoft Foundry sent a request.
    FOUNDRY_AGENT = 49, "foundry.agent";
    /// The memory of Microsoft Foundry took part in a run.
    FOUNDRY_MEMORY = 50, "foundry.memory";
    /// A client for embeddings of Microsoft Foundry sent a request.
    FOUNDRY_EMBEDDING = 51, "foundry.embedding";
    /// Microsoft Foundry evaluated answers.
    FOUNDRY_EVALS = 52, "foundry.evals";
    /// A program connected to a toolbox of Microsoft Foundry.
    FOUNDRY_TOOLBOX = 53, "foundry.toolbox";
    /// The client of Foundry Local sent a request.
    FOUNDRY_LOCAL = 54, "foundry_local";
    /// A host for hosted agents of Microsoft Foundry was made.
    FOUNDRY_HOSTING = 55, "foundry_hosting";
    /// A client of `OpenAI` or Azure `OpenAI` sent a request.
    OPENAI = 56, "openai";
    /// A client of Anthropic sent a request.
    ANTHROPIC = 57, "anthropic";
    /// A client of Amazon Bedrock sent a request.
    BEDROCK = 58, "bedrock";
    /// A client of Gemini sent a request.
    GEMINI = 59, "gemini";
    /// A client of Mistral sent a request.
    MISTRAL = 60, "mistral";
    /// A client of Ollama sent a request.
    OLLAMA = 61, "ollama";
    /// An agent of Claude Code ran.
    CLAUDE = 62, "claude";
    /// An agent of Copilot Studio ran.
    COPILOTSTUDIO = 63, "copilotstudio";
    /// An agent of GitHub Copilot ran.
    GITHUB_COPILOT = 64, "github_copilot";
    /// A provider that searches in Azure AI Search took part in a run.
    AZURE_AI_SEARCH = 65, "azure_ai_search";
    /// A store in Azure Cosmos DB was used.
    AZURE_COSMOS = 66, "azure_cosmos";
    /// The provider of Azure Content Understanding took part in a run.
    AZURE_CONTENTUNDERSTANDING = 67, "azure_contentunderstanding";
    /// A history or a search in Redis took part in a run.
    REDIS = 68, "redis";
    /// The memory of Mem0 took part in a run.
    MEM0 = 69, "mem0";
    /// The client of Microsoft Purview was used.
    PURVIEW = 70, "purview";
    /// An agent answered a screen through AG-UI.
    AG_UI = 72, "ag_ui";
    /// An agent answered in the chat window of `ChatKit`.
    CHATKIT = 73, "chatkit";
    /// The screen for developers was started.
    DEVUI = 74, "devui";
    /// An agent was made from a definition.
    DECLARATIVE_AGENT = 75, "declarative.agent";
    /// A workflow was made from a definition.
    DECLARATIVE_WORKFLOW = 76, "declarative.workflow";
    /// An Azure Functions app with durable agents was made.
    AZUREFUNCTIONS = 78, "azurefunctions";
    /// A shell tool ran a command.
    TOOLS_SHELL = 79, "tools.shell";
    /// Code of a model ran in the interpreter Monty.
    MONTY = 80, "monty";
    /// Code of a model ran in a virtual machine of Hyperlight.
    HYPERLIGHT = 81, "hyperlight";
    /// The memory in Azure Cosmos DB took part in a run.
    AZURE_COSMOS_MEMORY = 82, "azure_cosmos_memory";
    /// A server ran an agent for its callers.
    HOSTING = 83, "hosting";
    /// A server gave an agent as a tool of MCP.
    HOSTING_MCP = 85, "hosting.mcp";
    /// A server answered with the APIs of `OpenAI`.
    HOSTING_RESPONSES = 86, "hosting.responses";
    /// An agent answered in a chat of Telegram.
    HOSTING_TELEGRAM = 87, "hosting.telegram";
    /// The client of NVIDIA sent a request.
    NVIDIA = 89, "nvidia";
    /// The client of Cohere sent a request.
    COHERE = 90, "cohere";
    /// A host for the A2A protocol in Microsoft Foundry was made.
    FOUNDRY_HOSTING_A2A = 91, "foundry_hosting.a2a";
}
