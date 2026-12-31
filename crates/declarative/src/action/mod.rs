//! The actions of a workflow, one job per file.

mod activity;
mod agent;
mod approval;
mod conditions;
mod conversation;
mod fields;
mod http;
mod json_text;
mod loops;
mod mcp;
mod parse;
mod question;
mod shape;
mod tables;
mod term;
mod tool;
mod variables;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::Executor;

pub use agent::{AgentExternalInputRequest, AgentExternalInputResponse};
pub use approval::ToolApprovalResponse;
pub(crate) use conditions::Conditions;
pub(crate) use fields::Fields;
pub(crate) use loops::{Loop, Next, Start};
pub use mcp::McpToolApprovalRequest;
pub use question::{ExternalInputRequest, ExternalInputResponse};
pub use tool::{FunctionCallRequest, FunctionCallResponse, ToolApprovalRequest};

use crate::workflow::{Call, Names, Quick, Services, Shared, Step, asking, asking_twice, node};
use agent::CallAgent;
use http::SendRequest;
use mcp::CallServer;
use question::Question;
use tool::CallTool;

/// What an action does when it waits for nothing.
type Work = Box<dyn Fn(&mut Call) -> Result<()> + Send + Sync>;

/// The actions that are one node of the graph. The names of the control flow are in [`CONTROL`].
const KINDS: [&str; 26] = [
    "AddConversationMessage",
    "CancelAllDialogs",
    "CancelDialog",
    "CancelWorkflow",
    "ClearAllVariables",
    "CopyConversationMessages",
    "CreateConversation",
    "EditTable",
    "EditTableV2",
    "EndConversation",
    "EndDialog",
    "EndWorkflow",
    "HttpRequestAction",
    "InvokeAzureAgent",
    "InvokeFunctionTool",
    "InvokeMcpTool",
    "ParseValue",
    "Question",
    "RequestExternalInput",
    "ResetVariable",
    "RetrieveConversationMessage",
    "RetrieveConversationMessages",
    "SendActivity",
    "SetMultipleVariables",
    "SetTextVariable",
    "SetValue",
];

/// The actions that decide which one comes next.
const CONTROL: [&str; 6] = [
    "BreakLoop",
    "ConditionGroup",
    "ContinueLoop",
    "Foreach",
    "GotoAction",
    "If",
];

/// The name of a known kind of action, in the form of the documentation. The definition can write it in capitals, too.
pub(crate) fn known_kind(kind: &str) -> Option<&'static str> {
    let mut all = KINDS.iter().chain(&CONTROL).chain(&["SetVariable"]);
    all.find(|known| known.eq_ignore_ascii_case(kind)).copied()
}

/// All known kinds, for a message.
pub(crate) fn kinds() -> String {
    let all = KINDS.iter().chain(&CONTROL).chain(&["SetVariable"]);
    all.copied().collect::<Vec<_>>().join(", ")
}

/// True when nothing comes after the action.
pub(crate) fn is_end(kind: &str) -> bool {
    matches!(
        kind,
        "EndWorkflow"
            | "EndDialog"
            | "EndConversation"
            | "CancelDialog"
            | "CancelAllDialogs"
            | "CancelWorkflow"
    )
}

/// Makes the node of an action. `kind` comes from [`known_kind`].
///
/// # Errors
///
/// A field of the action is wrong.
pub(crate) fn make(fields: Fields<'_>, shared: &Shared, services: &Services) -> Result<Executor> {
    let Fields { id, kind, .. } = fields;
    let names = Names { id, kind };
    let work = match kind {
        kind if is_end(kind) => return node(names, shared, Quick(|_: &mut Call| Ok(None))),
        "SetValue" => variables::set(fields, &["path", "variable"])?,
        "SetVariable" => variables::set(fields, &["variable", "path"])?,
        "SetTextVariable" => variables::set_text(fields)?,
        "SetMultipleVariables" => variables::set_all(fields)?,
        "ResetVariable" => variables::reset(fields)?,
        "ClearAllVariables" => variables::clear(fields),
        "ParseValue" => parse::parse(fields)?,
        "EditTable" => tables::edit(fields)?,
        "EditTableV2" => tables::edit_records(fields)?,
        "SendActivity" => activity::send(fields),
        "CreateConversation" => conversation::create(fields)?,
        "AddConversationMessage" => conversation::add_message(fields)?,
        "CopyConversationMessages" => conversation::copy_messages(fields),
        "RetrieveConversationMessage" => conversation::get_message(fields)?,
        "RetrieveConversationMessages" => conversation::get_messages(fields)?,
        "Question" => return asking(names, shared, Question::read(fields)?),
        "InvokeAzureAgent" => return asking(names, shared, CallAgent::read(fields, services)?),
        "HttpRequestAction" => return node(names, shared, SendRequest::read(fields, services)?),
        "InvokeFunctionTool" => {
            let tool = CallTool::read(fields, services)?;
            return asking_twice::<
                ToolApprovalRequest,
                ToolApprovalResponse,
                FunctionCallRequest,
                FunctionCallResponse,
                _,
            >(names, shared, tool);
        }
        "InvokeMcpTool" => return asking(names, shared, CallServer::read(fields, services)?),
        "RequestExternalInput" => return asking(names, shared, Question::read_external(fields)?),
        _ => return Err(fields.error("this kind of action is not supported")),
    };
    let run = move |call: &mut Call| work(call).map(|()| Some(Step::Done));
    node(names, shared, Quick(run))
}

/// A value that an action cannot use.
fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
