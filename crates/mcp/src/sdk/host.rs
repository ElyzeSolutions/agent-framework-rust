//! Gives requests and notices of the server to our host.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use rmcp::model::{
    ClientCapabilities, ClientConfig, ElicitRequestParams, ElicitResult, ElicitationCapability,
    ErrorCode, ErrorData, FormElicitationCapability, Implementation, ProgressNotificationParam,
    SamplingCapability, TASKS_EXTENSION_ID, UrlElicitationCapability,
};
use rmcp::service::{NotificationContext, RequestContext};
use rmcp::{ClientHandler, RoleClient};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::progress::Listeners;
use super::{json, known_version};
use crate::McpError;
use crate::link::{LinkSetup, McpHost, Notice};

pub(super) struct HostHandler {
    host: Arc<dyn McpHost>,
    listeners: Listeners,
    config: ClientConfig,
}

impl HostHandler {
    pub(super) fn new(setup: &LinkSetup, listeners: Listeners) -> Self {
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
        if setup.offers_forms || setup.offers_addresses {
            let mut modes = ElicitationCapability::new();
            modes.form = setup.offers_forms.then(FormElicitationCapability::new);
            modes.url = setup.offers_addresses.then(UrlElicitationCapability::new);
            capabilities.elicitation = Some(modes);
        }
        let program = Implementation::new("agent-framework-rust", env!("CARGO_PKG_VERSION"));
        let mut config = ClientConfig::new(capabilities, program);
        let wish = setup.protocol_version.as_deref().map(known_version);
        if let Some(Ok(version)) = wish {
            config.protocol_version = version;
        }
        Self {
            host: Arc::clone(&setup.host),
            listeners,
            config,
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

/// Gives the question to our host as JSON, and its answer back. When the server takes the question back, the work for it stops.
async fn answer<'a, T: DeserializeOwned>(
    params: impl Serialize,
    context: &RequestContext<RoleClient>,
    ask: impl FnOnce(JsonMap) -> BoxFuture<'a, Result<JsonMap, McpError>>,
) -> Result<T, ErrorData> {
    let internal = |text: String| ErrorData::internal_error(text, None);
    let request = json(params).map_err(|error| internal(error.to_string()))?;
    let answer = tokio::select! {
        answer = ask(request) => answer.map_err(to_sdk_error)?,
        () = context.ct.cancelled() => return Err(internal("The question was taken back.".into())),
    };
    serde_json::from_value(Value::Object(answer)).map_err(|error| internal(error.to_string()))
}

#[expect(
    deprecated,
    reason = "servers with an older protocol use sampling and logging"
)]
impl ClientHandler for HostHandler {
    async fn create_message(
        &self,
        params: rmcp::model::CreateMessageRequestParams,
        context: RequestContext<RoleClient>,
    ) -> Result<rmcp::model::CreateMessageResult, ErrorData> {
        answer(params, &context, |request| self.host.sample(request)).await
    }

    async fn create_elicitation(
        &self,
        params: ElicitRequestParams,
        context: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        answer(params, &context, |request| self.host.elicit(request)).await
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

    async fn on_progress(
        &self,
        params: ProgressNotificationParam,
        _context: NotificationContext<RoleClient>,
    ) {
        self.listeners.tell(&params);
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
