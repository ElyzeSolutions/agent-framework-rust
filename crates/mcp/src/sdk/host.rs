//! Gives requests and notices of the server to our host.

use std::sync::Arc;

use rmcp::model::{
    ClientCapabilities, ClientConfig, ErrorCode, ErrorData, Implementation, SamplingCapability,
    TASKS_EXTENSION_ID,
};
use rmcp::service::{NotificationContext, RequestContext};
use rmcp::{ClientHandler, RoleClient};
use serde_json::Value;

use crate::McpError;
use crate::link::{LinkSetup, McpHost, Notice};

pub(super) struct HostHandler {
    host: Arc<dyn McpHost>,
    config: ClientConfig,
}

impl HostHandler {
    pub(super) fn new(setup: &LinkSetup) -> Self {
        let mut capabilities = ClientCapabilities::default();
        if setup.offers_tasks {
            let tasks = (TASKS_EXTENSION_ID.to_owned(), serde_json::Map::new());
            capabilities.extensions = Some([tasks].into());
        }
        if setup.offers_sampling {
            let mut sampling = SamplingCapability::default();
            sampling.tools = Some(serde_json::Map::new());
            capabilities.sampling = Some(sampling);
        }
        let program = Implementation::new("agent-framework-rust", env!("CARGO_PKG_VERSION"));
        Self {
            host: Arc::clone(&setup.host),
            config: ClientConfig::new(capabilities, program),
        }
    }
}

fn to_sdk_error(error: McpError) -> ErrorData {
    match error {
        McpError::Rpc {
            code,
            message,
            data,
        } => {
            let code = i32::try_from(code).map_or(ErrorCode::INTERNAL_ERROR, ErrorCode);
            ErrorData::new(code, message, data)
        }
        other => ErrorData::internal_error(other.to_string(), None),
    }
}

#[expect(
    deprecated,
    reason = "servers with an older protocol use sampling and logging"
)]
impl ClientHandler for HostHandler {
    async fn create_message(
        &self,
        params: rmcp::model::CreateMessageRequestParams,
        _context: RequestContext<RoleClient>,
    ) -> Result<rmcp::model::CreateMessageResult, ErrorData> {
        let internal =
            |error: serde_json::Error| ErrorData::internal_error(error.to_string(), None);
        let Value::Object(request) = serde_json::to_value(params).map_err(internal)? else {
            return Err(ErrorData::internal_error(
                "The request has no fields.",
                None,
            ));
        };
        let answer = self.host.sample(request).await.map_err(to_sdk_error)?;
        serde_json::from_value(Value::Object(answer)).map_err(internal)
    }

    async fn on_logging_message(
        &self,
        params: rmcp::model::LoggingMessageNotificationParam,
        _context: NotificationContext<RoleClient>,
    ) {
        let level = match serde_json::to_value(params.level) {
            Ok(Value::String(level)) => level,
            _ => "info".to_owned(),
        };
        let data = params.data;
        self.host.notice(Notice::Log { level, data });
    }

    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.host.notice(Notice::ToolsChanged);
    }

    async fn on_prompt_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.host.notice(Notice::PromptsChanged);
    }

    fn get_info(&self) -> ClientConfig {
        self.config.clone()
    }
}
