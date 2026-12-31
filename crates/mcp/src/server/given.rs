//! A link that belongs to the program.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;

use crate::McpError;
use crate::link::{LinkFacts, LinkSetup, ListWatch, McpConnector, McpLink, McpRequest, Target};

/// Always gives the same link.
pub(super) struct GivenLink {
    link: Arc<dyn McpLink>,
}

impl GivenLink {
    pub(super) fn new(link: Arc<dyn McpLink>) -> Self {
        let link = Arc::new(Borrowed(link));
        Self { link }
    }
}

impl McpConnector for GivenLink {
    fn target(&self) -> &Target {
        &Target::Other
    }

    fn connect(&self, _setup: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>> {
        Box::pin(std::future::ready(Ok(Arc::clone(&self.link))))
    }
}

/// Never closes the link: only the program may do that.
struct Borrowed(Arc<dyn McpLink>);

impl McpLink for Borrowed {
    fn facts(&self) -> &LinkFacts {
        self.0.facts()
    }

    fn request(&self, request: McpRequest) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        self.0.request(request)
    }

    fn watch(&self) -> BoxFuture<'_, Result<Box<dyn ListWatch>, McpError>> {
        self.0.watch()
    }

    fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }
}
