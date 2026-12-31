//! The scenario: an agent, its tools, the scripted model and the turns.
//!
//! These types check the format. A runner reads the JSON itself, so many fields here only have a type.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::answer::Answer;

/// One scenario file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// What the scenario proves.
    pub why: String,
    /// How the turns run. The default is both modes.
    #[serde(default = "both_modes")]
    pub modes: Vec<Mode>,
    /// Compare what the framework gives to `OpenTelemetry` too.
    #[serde(default)]
    pub telemetry: Option<Telemetry>,
    /// The agent.
    #[serde(default)]
    pub agent: Agent,
    /// Agents that work one after the other, in place of `agent`.
    #[serde(default)]
    pub workflow: Option<Workflow>,
    /// The turns of the conversation.
    pub turns: Vec<Turn>,
}

fn both_modes() -> Vec<Mode> {
    vec![Mode::Whole, Mode::Stream]
}

/// What the framework may tell `OpenTelemetry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Telemetry {
    /// Only facts: the switch for private data is off, as without any setting.
    Facts,
    /// Also messages, instructions, arguments, results and texts of errors.
    PrivateData,
}

/// How the caller asks for an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// One whole answer.
    Whole,
    /// Live updates.
    Stream,
}

impl Mode {
    /// The name in the files.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Stream => "stream",
        }
    }
}

/// A workflow that the caller uses as an agent. Each agent gets what the ones before it said, and the last one answers.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    /// The name.
    pub name: String,
    /// The agents in their order.
    pub agents: Vec<Agent>,
}

/// The agent under test.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Agent {
    /// The name of the agent.
    pub name: Option<String>,
    /// The instructions.
    pub instructions: Option<String>,
    /// The options of each model request.
    pub options: Map<String, Value>,
    /// The tools.
    pub tools: Vec<Tool>,
    /// MCP servers whose tools the agent has. The model server plays them too.
    pub mcp: Vec<McpServer>,
    /// The settings of the function-calling loop.
    pub function_invocation: Map<String, Value>,
    /// Where the history lives.
    pub history: History,
    /// Settings of the history in memory.
    pub history_settings: Map<String, Value>,
    /// The history is saved after each model call.
    pub history_after_each_model_call: bool,
    /// Compaction before each model call of a run.
    pub compaction: Option<Compaction>,
    /// Compaction of the stored history, before or after a run.
    pub stored_history_compaction: Option<StoredHistoryCompaction>,
    /// The middleware for standing approvals.
    pub standing_approvals: Option<StandingApprovals>,
    /// The middleware that puts queued messages into a run.
    pub message_injection: bool,
    /// Named middlewares, from the outside to the inside.
    pub middleware: Vec<Middleware>,
    /// Named context providers.
    pub context: Vec<Context>,
}

/// An MCP server.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServer {
    /// The name. The address is `<url>/mcp/<name>`.
    pub name: String,
    /// The tools.
    pub tools: Vec<McpTool>,
}

/// A tool of an MCP server.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpTool {
    /// The name.
    pub name: String,
    /// The description.
    pub description: String,
    /// The JSON schema of the arguments.
    pub parameters: Map<String, Value>,
    /// The text that it returns.
    #[serde(default)]
    pub result: Option<String>,
    /// It says that it failed, with this text.
    #[serde(default)]
    pub error: Option<String>,
}

/// Where the history lives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum History {
    /// No session.
    #[default]
    None,
    /// A session with its messages in memory. The requests have `store = false`.
    Memory,
    /// A session, and the service keeps the messages.
    Service,
}

/// A tool.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    /// The name.
    pub name: String,
    /// The description.
    #[serde(default)]
    pub description: String,
    /// The JSON schema of the arguments.
    #[serde(default)]
    pub parameters: Option<Map<String, Value>>,
    /// `always_require` or `never_require`.
    #[serde(default)]
    pub approval: Option<String>,
    /// How often the tool can run.
    #[serde(default)]
    pub max_invocations: Option<u64>,
    /// How often the tool can fail.
    #[serde(default)]
    pub max_invocation_exceptions: Option<u64>,
    /// The model does not see the tool. The framework gives its calls to the host.
    #[serde(default)]
    pub hidden: bool,
    /// The host answers the call. The tool is a declaration only.
    #[serde(default)]
    pub host_answers: bool,
    /// The tool gives its work to this agent. Its requests use the next scripted answers.
    #[serde(default)]
    pub agent: Option<Box<Agent>>,
    /// What the tool does.
    #[serde(default)]
    pub result: Option<ToolResult>,
    /// What the tool does at each call. The last entry is repeated.
    #[serde(default)]
    pub results: Vec<ToolResult>,
}

/// What a tool does at one call.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ToolResult {
    /// It returns this JSON value. `null` is also a value.
    #[serde(deserialize_with = "given")]
    pub value: Option<Value>,
    /// It returns these contents, in the JSON form of the framework.
    pub contents: Option<Vec<Value>>,
    /// It fails with this text.
    pub error: Option<String>,
    /// It waits first.
    pub delay_ms: u64,
    /// It puts this message into the queue of the session.
    pub steer: Option<String>,
}

fn given<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// Compaction: a named strategy with its settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "strategy", rename_all = "snake_case", deny_unknown_fields)]
pub enum Compaction {
    /// Removes the oldest groups when there are too many messages or tokens.
    Truncation {
        /// The limit that starts the compaction.
        max_n: u64,
        /// The target.
        compact_to: u64,
        /// Count tokens and not messages.
        #[serde(default)]
        count_tokens: bool,
        /// Keep the first user message.
        #[serde(default)]
        preserve_first_user_group: bool,
    },
    /// Keeps the last groups.
    SlidingWindow {
        /// The number of groups.
        keep_last_groups: u64,
        /// Keep the system messages.
        #[serde(default)]
        preserve_system: Option<bool>,
    },
    /// Removes old tool calls with their results.
    SelectiveToolCall {
        /// The number of tool groups that stay.
        keep_last_tool_call_groups: u64,
    },
    /// Replaces old tool calls with a short text.
    ToolResult {
        /// The number of tool groups that stay.
        keep_last_tool_call_groups: u64,
    },
    /// A model writes a summary of the old messages. Its request uses the next scripted answer.
    Summarization {
        /// The number of messages that stay.
        target_count: u64,
        /// The number of messages above the target that starts the compaction.
        threshold: u64,
    },
    /// Runs strategies until the history fits into a token budget.
    TokenBudget {
        /// The budget.
        token_budget: u64,
        /// The strategies.
        strategies: Vec<Compaction>,
    },
    /// Removes tool results and then old groups, measured against the context window.
    ContextWindow {
        /// The size of the context window.
        max_context_window_tokens: u64,
        /// The tokens for the answer.
        max_output_tokens: u64,
        /// The number of tool groups that stay.
        #[serde(default)]
        keep_last_tool_call_groups: Option<u64>,
    },
    /// The model starts another strategy with a tool call.
    AgentTriggered {
        /// The strategy.
        inner: Box<Compaction>,
        /// Remove the tool call that started it.
        #[serde(default)]
        exclude_trigger: bool,
    },
}

/// Compaction of the stored history.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StoredHistoryCompaction {
    /// Runs on the loaded messages before a run.
    pub before: Option<Compaction>,
    /// Runs on the stored messages after a run.
    pub after: Option<Compaction>,
}

/// The middleware for standing approvals.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StandingApprovals {
    /// Calls of these tools are approved without a question.
    pub auto_approve: Vec<String>,
}

/// A named middleware.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Middleware {
    /// Function middleware: sets arguments before the tool runs.
    RepairArguments {
        /// The tool.
        tool: String,
        /// The values that it sets.
        arguments: Map<String, Value>,
    },
    /// Function middleware: ends the run.
    Terminate {
        /// The tool.
        tool: String,
        /// The tool runs first.
        #[serde(default)]
        after_the_tool: bool,
        /// The result of the call.
        #[serde(default)]
        result: Option<String>,
    },
    /// Function middleware: fails.
    Fail {
        /// The tool.
        tool: String,
        /// The text of the error.
        message: String,
        /// The whole run fails, not only the call.
        #[serde(default)]
        fail_the_run: bool,
        /// It waits first, so that the other calls of the batch have a known state.
        #[serde(default)]
        delay_ms: u64,
    },
    /// Function middleware: gives another result after the tool ran.
    ReplaceResult {
        /// The tool.
        tool: String,
        /// The new result.
        result: String,
    },
    /// Function middleware: gives a result and does not run the tool.
    AnswerForTool {
        /// The tool.
        tool: String,
        /// The result.
        result: String,
    },
    /// Chat middleware: adds a user message to each model request.
    AddToEachRequest {
        /// The text.
        text: String,
    },
    /// Chat middleware: changes the text of each answer to upper case, also in live updates.
    UpperCaseText {},
    /// Agent middleware: changes the text of the answer of a run to upper case, also in live updates.
    UpperCaseAnswer {},
    /// Agent middleware: gives an answer and does not start a run.
    AnswerForAgent {
        /// The text.
        text: String,
    },
    /// Agent middleware: ends before the run starts.
    TerminateAgent {},
}

/// A named context provider.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Context {
    /// Adds instructions before each run.
    Instructions {
        /// The text.
        text: String,
    },
    /// Adds messages before each run.
    Messages {
        /// The messages in the form of [`Turn::input`].
        messages: Vec<Value>,
    },
    /// Adds a tool before each run.
    Tools {
        /// The tools.
        tools: Vec<Tool>,
    },
}

/// One turn: the caller starts a run.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Turn {
    /// A text, or messages with `role` and `text` or `contents`.
    pub input: Option<Value>,
    /// The mode of this turn, when it is not the mode of the scenario.
    pub mode: Option<Mode>,
    /// Options for this run only.
    pub options: Map<String, Value>,
    /// Decisions about earlier approval requests.
    pub approvals: Vec<Approval>,
    /// Results of the host for calls of declaration-only tools.
    pub host_results: Vec<HostResult>,
    /// Before the turn, the session goes through JSON into a new agent object.
    pub restart: bool,
    /// The turn runs without the session.
    pub without_session: bool,
    /// The caller stops before the end.
    pub stop: Option<Stop>,
    /// The run must fail with this kind of error.
    pub must_fail: Option<String>,
    /// The answers of the model, one for each request.
    pub model: Vec<Answer>,
}

/// A decision about an approval request.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    /// The number of the request, counted from 0 over all turns.
    pub request: usize,
    /// The decision.
    pub decision: Decision,
    /// Other arguments than the request has.
    #[serde(default)]
    pub changed_arguments: Option<Map<String, Value>>,
    /// Another id than the request has.
    #[serde(default)]
    pub forged_id: Option<String>,
}

/// What a person decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Run this call.
    Approve,
    /// Do not run this call.
    Refuse,
    /// Run this call and all later calls of the tool.
    ApproveToolAlways,
    /// Run this call and all later calls of the tool with the same arguments.
    ApproveArgumentsAlways,
}

/// The result of the host for one call.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostResult {
    /// The `call_id`.
    pub call: String,
    /// The result.
    pub result: Value,
}

/// When the caller stops.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Stop {
    /// After this number of live updates.
    AfterUpdates(usize),
    /// When this tool starts.
    WhenToolStarts(String),
}
