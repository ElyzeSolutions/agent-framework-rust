//! What a layer does not change.

/// Writes the methods of a [`ChatClient`](agent_framework_core::ChatClient) that give what the next client gives. The next client is in this
/// field.
macro_rules! same_as_next {
    ($($field:tt)+) => {
        fn info(&self) -> &agent_framework_core::ClientInfo {
            self.$($field)+.info()
        }

        fn web_search_tool(&self) -> Option<agent_framework_core::Tool> {
            self.$($field)+.web_search_tool()
        }

        fn shell_tool(
            &self,
            tool: agent_framework_core::Tool,
        ) -> agent_framework_core::types::Result<Option<agent_framework_core::Tool>> {
            self.$($field)+.shell_tool(tool)
        }

        fn close(
            &self,
        ) -> agent_framework_core::BoxFuture<'_, agent_framework_core::types::Result<()>> {
            self.$($field)+.close()
        }
    };
}

pub(crate) use same_as_next;
