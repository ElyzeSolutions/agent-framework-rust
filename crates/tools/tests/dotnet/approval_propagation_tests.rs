use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{
    BoxFuture, ContextProvider, StateId, Tool, ToolBody, ToolContext, ToolError, Turn,
};
use agent_framework_tools::code_act::parts::needs_approval;
use agent_framework_tools::code_act::{CodeActApproval, CodeActOptions, CodeActProvider};

use crate::code::{function, python, unchecked};
use crate::sample::tool;

fn gated() -> Tool {
    tool("approval_gated_shell", "").needs_approval()
}

/// Whether a run must ask before the code.
async fn asks(provider: &CodeActProvider) -> bool {
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    let [tool] = turn.tools.as_slice() else {
        panic!("not one tool");
    };
    assert_eq!(tool.name(), "execute_code");
    tool.spec().needs_approval
}

fn provider(options: CodeActOptions) -> CodeActProvider {
    CodeActProvider::new(python(), options).unwrap()
}

#[test]
fn compute_approval_required_always_require_no_tools_returns_true() {
    assert!(needs_approval(CodeActApproval::Always, &[]));
}

#[test]
fn compute_approval_required_always_require_without_gated_tool_returns_true() {
    assert!(needs_approval(CodeActApproval::Always, &[tool("t", "")]));
}

#[test]
fn compute_approval_required_never_require_no_tools_returns_false() {
    assert!(!needs_approval(CodeActApproval::FromTools, &[]));
}

#[test]
fn compute_approval_required_never_require_without_gated_tool_returns_false() {
    let tools = [tool("t", "")];
    assert!(!needs_approval(CodeActApproval::FromTools, &tools));
}

#[test]
fn compute_approval_required_never_require_with_gated_tool_returns_true() {
    let tools = [tool("t", ""), gated()];
    assert!(needs_approval(CodeActApproval::FromTools, &tools));
}

#[tokio::test]
async fn provide_ai_context_async_with_gated_tool_wraps_execute_code_in_approval_required_async() {
    let options = CodeActOptions {
        tools: vec![gated()],
        ..unchecked()
    };
    assert!(asks(&provider(options)).await);
}

#[tokio::test]
async fn provide_ai_context_async_tool_added_after_construction_wraps_execute_code_in_approval_required_async()
 {
    let provider = provider(unchecked());
    assert!(!asks(&provider).await);
    provider.add_tools([gated()]).unwrap();
    assert!(asks(&provider).await);
}

#[tokio::test]
async fn provide_ai_context_async_always_require_wraps_execute_code_in_approval_required_async() {
    let options = CodeActOptions {
        approval: CodeActApproval::Always,
        ..unchecked()
    };
    assert!(asks(&provider(options)).await);
}

#[tokio::test]
async fn provide_ai_context_async_without_gated_tool_does_not_require_approval_async() {
    let options = CodeActOptions {
        tools: vec![tool("ping", "")],
        ..unchecked()
    };
    assert!(!asks(&provider(options)).await);
}

#[test]
fn local_execute_code_function_with_gated_tool_exposes_approval_required_service() {
    let function = function(CodeActOptions {
        tools: vec![gated()],
        ..unchecked()
    });
    assert_eq!(function.name(), "execute_code");
    assert!(function.spec().needs_approval);
}

#[test]
fn local_execute_code_function_always_require_exposes_approval_required_service() {
    let function = function(CodeActOptions {
        approval: CodeActApproval::Always,
        ..unchecked()
    });
    assert!(function.spec().needs_approval);
}

#[test]
fn local_execute_code_function_without_gated_tool_does_not_expose_approval_required_service() {
    let function = function(CodeActOptions {
        tools: vec![tool("ping", "")],
        ..unchecked()
    });
    assert!(!function.spec().needs_approval);
}

/// The code can start the agent, so a server must know what it remembers.
#[tokio::test]
async fn the_code_tool_and_its_provider_name_the_memory_behind_a_tool() {
    struct Starts(StateId);

    impl ToolBody for Starts {
        fn call(
            &self,
            _: JsonMap,
            _: ToolContext,
        ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn state_ids(&self) -> Vec<StateId> {
            vec![self.0.clone()]
        }
    }

    let memory = StateId::new();
    let schema = serde_json::json!({"type": "object"});
    let tool = Tool::from_body("ask", "", schema, Starts(memory.clone()));
    let provider = provider(unchecked());
    assert_eq!(provider.state_ids(), []);
    provider.add_tools([tool]).unwrap();
    assert_eq!(provider.state_ids(), std::slice::from_ref(&memory));
    assert_eq!(provider.tool().unwrap().state_ids(), [memory]);
}
