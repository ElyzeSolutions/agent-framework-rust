//! Names of the values that the framework keeps in the state of a session. The names are the ones of the Python version.

/// Requests for an approval, the groups of a pause, and standing rules.
pub const APPROVALS: &str = "tool_approval";
/// Results of tools that no accepted request and no history has yet.
pub const SETTLEMENT: &str = "_pending_function_settlement";
/// Counters and used time of a run that waits for a person.
pub const BUDGET: &str = "_function_invocation_budget_state";
/// Messages that wait for the next model call.
pub const LATE_MESSAGES: &str = "message_injection.pending_messages";
/// The history in memory.
pub const HISTORY: &str = "in_memory";
/// The calls that run now. The Python version does not know it and keeps it.
pub const OPEN_BATCH: &str = "_open_function_batch";
/// True while a workflow runs the agent. Then a history does not save the results of tools that wait next to a call for a computer:
/// the workflow gives them back together with the answer of the computer.
pub const DEFERRED_RESULTS: &str = "workflow.defer_computer_function_results";
/// Late messages that a run took and that no answer has carried. The Python version does not know it and keeps it.
pub const TAKEN_MESSAGES: &str = "_taken_late_messages";
