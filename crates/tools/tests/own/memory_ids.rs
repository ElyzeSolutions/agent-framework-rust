//! A server must know which memory a code tool can reach.

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{
    BoxFuture, ContextProvider, StateId, Tool, ToolBody, ToolContext, ToolError,
};
use agent_framework_tools::code_act::CodeActProvider;

use crate::code::{python, unchecked};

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
    let provider = CodeActProvider::new(python(), unchecked()).unwrap();
    assert_eq!(provider.state_ids(), []);
    provider.add_tools([tool]).unwrap();
    assert_eq!(provider.state_ids(), std::slice::from_ref(&memory));
    assert_eq!(provider.tool().unwrap().state_ids(), [memory]);
}
