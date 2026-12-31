//! A client with layers around it offers the same tools as before.

use std::num::NonZeroUsize;
use std::sync::Arc;

use agent_framework_clients::{CacheScope, ChatLayers as _, MemoryStore, NearestTools};
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Compaction, Tool,
};
use agent_framework_media::ServiceInfo;
use agent_framework_media::image::{ImageGenerator, ImageRequest, ImageResponse};
use agent_framework_testkit::{FakeClient, tool};

use crate::tools::Words;

/// A client with a search and a shell.
struct Offers(FakeClient);

impl ChatClient for Offers {
    fn info(&self) -> &ClientInfo {
        self.0.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.0.respond(request)
    }

    fn web_search_tool(&self) -> Option<Tool> {
        Some(Tool::service(JsonMap::new()))
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        Ok(Some(tool.with_kind("shell")))
    }
}

struct NoImages(ServiceInfo);

impl ImageGenerator for NoImages {
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn generate(&self, _: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        unreachable!("no test makes an image")
    }
}

#[test]
fn the_layers_hide_no_tool_of_the_service() {
    let layers = || Offers(FakeClient::default()).layers();
    let one = NonZeroUsize::MIN;
    let clients: [Arc<dyn ChatClient>; 6] = [
        layers().build(),
        layers().configure(|_| {}).build(),
        layers()
            .cached(MemoryStore::new(1000), CacheScope::everyone())
            .build(),
        layers().reduced(Compaction::default()).build(),
        layers()
            .select_tools(NearestTools::new(Words::default(), one))
            .build(),
        layers().images(NoImages(ServiceInfo::default())).build(),
    ];
    for client in clients {
        assert!(client.web_search_tool().is_some());
        let run = tool("run", &["command"], |_| String::new());
        let shell = client.shell_tool(run).unwrap().unwrap();
        assert_eq!(shell.spec().kind.as_deref(), Some("shell"));
    }
}
