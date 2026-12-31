//! An MCP connection in memory that never ends in order.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_mcp::{
    LinkFacts, LinkSetup, McpConnector, McpError, McpLink, McpRequest, Target,
};
use serde_json::json;

#[derive(Clone)]
pub struct Silent {
    facts: LinkFacts,
    fails: bool,
}

impl Silent {
    /// With `fails` no call of a tool has a result.
    pub fn new(fails: bool) -> Self {
        Self {
            facts: LinkFacts::default(),
            fails,
        }
    }
}

impl McpConnector for Silent {
    fn target(&self) -> &Target {
        &Target::Other
    }

    fn connect(&self, _: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>> {
        let link: Arc<dyn McpLink> = Arc::new(self.clone());
        Box::pin(async { Ok(link) })
    }
}

impl McpLink for Silent {
    fn facts(&self) -> &LinkFacts {
        &self.facts
    }

    fn request(&self, _: McpRequest) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(async {
            if self.fails {
                return Err(McpError::rpc(-1, "call failed"));
            }
            Ok(JsonMap::from_iter([("content".to_owned(), json!([]))]))
        })
    }

    fn is_closed(&self) -> bool {
        false
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::pending())
    }
}
