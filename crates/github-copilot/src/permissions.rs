//! An answer "for the session" gets the scope of its question.
//!
//! GitHub Copilot ends with an error when it gets such an answer without a scope.

use copilot_sdk::rpc::{
    PermissionDecision, PermissionDecisionApproveForSession,
    PermissionDecisionApproveForSessionApproval as Approval,
    PermissionDecisionApproveForSessionApprovalCommands as Commands,
    PermissionDecisionApproveForSessionApprovalCustomTool as CustomTool,
    PermissionDecisionApproveForSessionApprovalExtensionEnvAccess as ExtensionEnvAccess,
    PermissionDecisionApproveForSessionApprovalExtensionLaunch as ExtensionLaunch,
    PermissionDecisionApproveForSessionApprovalExtensionManagement as ExtensionManagement,
    PermissionDecisionApproveForSessionApprovalMcp as Mcp,
    PermissionDecisionApproveForSessionApprovalMemory as ApprovalMemory,
    PermissionDecisionApproveForSessionApprovalRead as ApprovalRead,
    PermissionDecisionApproveForSessionApprovalWorkflow as Workflow,
    PermissionDecisionApproveForSessionApprovalWrite as ApprovalWrite,
    PermissionDecisionApproveOnce,
};
use serde_json::Value;

use crate::events::text;

/// Completes the answer of the caller. The scope never gets wider than the question: without a safe scope the answer is for this one
/// question only.
pub(crate) fn complete(decision: PermissionDecision, question: &Value) -> PermissionDecision {
    let PermissionDecision::ApproveForSession(for_session) = &decision else {
        return decision;
    };
    if for_session.approval.is_some() || for_session.domain.is_some() {
        return decision;
    }
    let kind = text(question, "kind").unwrap_or("unknown");
    let approval = if kind == "url" {
        tracing::warn!(
            "Permission handler returned an unscoped 'approve-for-session' decision for a URL prompt, but Agent Framework cannot safely derive the Copilot CLI's exact URL permission scope. Approving this request only. Set the domain of the decision to approve a domain for the session."
        );
        None
    } else if can_offer(question, kind) {
        let approval = scope(question, kind);
        if approval.is_none() {
            tracing::warn!(
                "Permission handler returned an unscoped 'approve-for-session' decision for a '{kind}' prompt, which has no session-scoped approval. Approving this request only."
            );
        }
        approval
    } else {
        tracing::warn!(
            "Permission handler returned an 'approve-for-session' decision for a '{kind}' prompt that does not offer session-scoped approval. Approving this request only."
        );
        None
    };
    match approval {
        None => once(),
        approval => PermissionDecision::ApproveForSession(PermissionDecisionApproveForSession {
            approval,
            ..Default::default()
        }),
    }
}

/// Whether this decision allows the call that the question is about. A kind that nobody knows here is no yes.
pub(crate) fn is_yes(decision: &PermissionDecision) -> bool {
    use PermissionDecision as Kind;
    matches!(
        decision,
        Kind::ApproveOnce(_)
            | Kind::ApproveForSession(_)
            | Kind::ApproveForLocation(_)
            | Kind::ApprovePermanently(_)
            | Kind::Approved(_)
            | Kind::ApprovedForSession(_)
            | Kind::ApprovedForLocation(_)
    )
}

pub(crate) fn once() -> PermissionDecision {
    PermissionDecision::ApproveOnce(PermissionDecisionApproveOnce::default())
}

/// Some questions say whether the answer can be for the session.
fn can_offer(question: &Value, kind: &str) -> bool {
    let name = match kind {
        "workflow" => "canPersistApproval",
        _ => "canOfferSessionApproval",
    };
    question.get(name) != Some(&Value::Bool(false))
}

fn scope(question: &Value, kind: &str) -> Option<Approval> {
    let owned = |name| text(question, name).map(str::to_owned);
    Some(match kind {
        "shell" => {
            let commands = question.get("commands")?.as_array()?.iter();
            // One that cannot be read must not leave the list: then the question would ask for more than the answer covers.
            let identifiers = commands.map(|one| Some(text(one, "identifier")?.to_owned()));
            Approval::Commands(Commands {
                command_identifiers: identifiers.collect::<Option<_>>()?,
                ..Default::default()
            })
        }
        "read" => Approval::Read(ApprovalRead::default()),
        "write" => Approval::Write(ApprovalWrite::default()),
        "memory" => Approval::Memory(ApprovalMemory::default()),
        "mcp" => Approval::Mcp(Mcp {
            server_name: owned("serverName")?,
            // Without a name, the answer would be for all tools of the server.
            tool_name: Some(owned("toolName")?),
            ..Default::default()
        }),
        "custom-tool" => Approval::CustomTool(CustomTool {
            tool_name: owned("toolName")?,
            ..Default::default()
        }),
        "extension-management" => Approval::ExtensionManagement(ExtensionManagement {
            operation: Some(owned("operation")?),
            ..Default::default()
        }),
        "workflow" => Approval::Workflow(Workflow {
            approval_key: Some(owned("approvalKey")?),
            ..Default::default()
        }),
        "extension-launch" => Approval::ExtensionLaunch(ExtensionLaunch {
            extension_name: owned("extensionName")?,
            ..Default::default()
        }),
        "extension-env-access" => {
            let variables = question.get("environmentVariables")?.as_array()?.iter();
            let variables = variables.map(|one| one.as_str().map(str::to_owned));
            Approval::ExtensionEnvAccess(ExtensionEnvAccess {
                environment_variables: variables.collect::<Option<_>>()?,
                extension_name: owned("extensionName")?,
                ..Default::default()
            })
        }
        _ => return None,
    })
}
