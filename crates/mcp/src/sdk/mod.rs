//! The border to the SDK `rmcp`. No other module names it.

mod call;
mod definitions;
mod direct;
mod errors;
mod headers;
mod host;
#[cfg(feature = "http")]
mod http;
#[cfg(feature = "http")]
mod http_errors;
#[cfg(feature = "http")]
mod http_lists;
mod process;
mod progress;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ClientRequest, CompleteRequest,
    GetPromptRequestParams, GetPromptResponse, GetSkillRequest, GetTaskParams, ListPromptsRequest,
    ListResourceTemplatesRequest, ListResourcesRequest, ListSkillsRequest, ListToolsRequest,
    PaginatedRequestParams, PingRequest, ProtocolVersion, ReadResourceRequest,
    ReadResourceRequestParams, ReadResourceResponse, ServerNotification, ServerPeerInfo,
    ServerResult, SubscriptionFilter,
};
use rmcp::service::{
    ClientCacheConfig, ClientLifecycleMode, RunningService, RunningServiceCancellationToken,
    Subscription, serve_client_with_lifecycle,
};
use rmcp::transport::Transport;
use rmcp::{Peer, RoleClient, ServiceError};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::Mutex;

use self::call::Caller;
use self::errors::{connect_error, request_error};
use self::host::HostHandler;
use self::progress::Listeners;
use crate::McpError;
use crate::link::{LinkFacts, LinkSetup, ListWatch, McpLink, McpRequest, Notice, SharedHeaders};
use crate::progress::CallProgress;

#[cfg(feature = "http")]
pub(crate) use self::http::{ConfigureHttp, HttpConnector};
pub(crate) use self::process::ProcessConnector;
pub use self::process::ServerCommand;

/// The key for the log level in each request of protocol 2026-07-28.
const LOG_LEVEL_KEY: &str = "io.modelcontextprotocol/logLevel";

/// How long a connection may take to end in order. After that it is cut.
const CLOSE_TIME: Duration = Duration::from_secs(5);

type Service = RunningService<RoleClient, HostHandler>;

/// One open connection of the SDK.
struct SdkLink {
    facts: LinkFacts,
    log_level: Option<String>,
    headers: SharedHeaders,
    peer: Peer<RoleClient>,
    listeners: Listeners,
    stop: std::sync::Mutex<Option<RunningServiceCancellationToken>>,
    // `None` after the close.
    service: Mutex<Option<Service>>,
}

/// Opens a connection over a transport of the SDK. Without a wish of the program it tries protocol 2026-07-28 first, then the older
/// handshake.
async fn open<T>(transport: T, setup: &LinkSetup) -> Result<Arc<dyn McpLink>, McpError>
where
    T: Transport<RoleClient> + 'static,
{
    let wish = setup.protocol_version.as_deref().map(known_version);
    let mode = match wish.transpose()? {
        None => ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::LATEST],
            legacy_version: None,
        },
        // The handler names the version.
        Some(version) if version.has_initialize() => ClientLifecycleMode::Initialize,
        Some(version) => ClientLifecycleMode::Discover {
            preferred_versions: vec![version],
        },
    };
    let listeners = Listeners::default();
    let handler = HostHandler::new(setup, listeners.clone());
    let service = serve_client_with_lifecycle(handler, transport, mode)
        .await
        .map_err(|error| connect_error(&error).without(&setup.headers.get()))?;
    // An old list in place of an error would hide that a sign-in ended.
    let cache = ClientCacheConfig::default().with_serve_stale_on_error(false);
    service.peer().set_response_cache_config(cache).await;
    let facts = service.peer_info().map(|info| facts(&info));
    let facts = facts.unwrap_or_default();
    Ok(Arc::new(SdkLink {
        // An old server gets it with a request of its own.
        log_level: setup.log_level.clone().filter(|_| !facts.is_legacy),
        facts,
        headers: setup.headers.clone(),
        listeners,
        peer: service.peer().clone(),
        stop: std::sync::Mutex::new(Some(service.cancellation_token())),
        service: Mutex::new(Some(service)),
    }))
}

/// The version of the protocol with this name.
pub(crate) fn known_version(name: &str) -> Result<ProtocolVersion, McpError> {
    let mut versions = ProtocolVersion::KNOWN_VERSIONS.iter();
    let version = versions.find(|version| version.as_str() == name);
    version.cloned().ok_or_else(|| {
        McpError::Other(format!(
            "The protocol version '{name}' is not known. The newest one is {}.",
            ProtocolVersion::LATEST
        ))
    })
}

fn facts(info: &ServerPeerInfo) -> LinkFacts {
    let capabilities = &info.capabilities;
    let changes = |value: Option<bool>| value == Some(true);
    LinkFacts {
        protocol_version: Some(info.protocol_version.to_string()),
        is_legacy: info.protocol_version.has_initialize(),
        tools: capabilities.tools.is_some(),
        prompts: capabilities.prompts.is_some(),
        resources: capabilities.resources.is_some(),
        logging: capabilities.logging.is_some(),
        list_changes: capabilities
            .tools
            .as_ref()
            .is_some_and(|tools| changes(tools.list_changed))
            || capabilities
                .prompts
                .as_ref()
                .is_some_and(|prompts| changes(prompts.list_changed)),
        tasks: capabilities.supports_tasks(),
        skills: capabilities.supports_skills(),
        server_name: info.server_info.as_ref().map(|server| server.name.clone()),
        instructions: info.instructions.clone(),
    }
}

fn json(result: impl Serialize) -> Result<JsonMap, McpError> {
    match serde_json::to_value(result) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Ok(JsonMap::new()),
        Err(error) => Err(McpError::Other(error.to_string())),
    }
}

/// A page of tools or prompts, with each definition as the server sent it.
fn definitions(page: impl Serialize) -> Result<JsonMap, McpError> {
    json(page).map(definitions::restore)
}

impl SdkLink {
    /// The parameters as the SDK wants them. Our request makes JSON of the protocol, so this fails only for a wrong value.
    fn typed<T: DeserializeOwned>(&self, request: &McpRequest) -> Result<T, McpError> {
        let mut params = request.params();
        if let Some(level) = &self.log_level
            && let Value::Object(meta) = params
                .entry("_meta")
                .or_insert_with(|| Value::Object(JsonMap::new()))
        {
            meta.insert(LOG_LEVEL_KEY.into(), level.as_str().into());
        }
        serde_json::from_value(Value::Object(params))
            .map_err(|error| McpError::Other(error.to_string()))
    }

    /// Sends a request. The texts of an error have no part of the headers.
    async fn send_safely(
        &self,
        request: McpRequest,
        progress: Option<CallProgress>,
    ) -> Result<JsonMap, McpError> {
        let result = self.send(request, progress).await;
        result.map_err(|error| error.without(&self.headers.get()))
    }

    async fn send(
        &self,
        request: McpRequest,
        progress: Option<CallProgress>,
    ) -> Result<JsonMap, McpError> {
        let peer = &self.peer;
        if peer.is_transport_closed() {
            return Err(McpError::Closed);
        }
        let failed = |error| request_error(&error);
        match &request {
            McpRequest::ListTools { .. } => {
                let params: PaginatedRequestParams = self.typed(&request)?;
                if params.cursor.is_some() {
                    let request = ListToolsRequest::with_param(params);
                    return self.next_page(request.into()).await;
                }
                definitions(peer.list_tools(Some(params)).await.map_err(failed)?)
            }
            McpRequest::ListPrompts { .. } => {
                let params: PaginatedRequestParams = self.typed(&request)?;
                if params.cursor.is_some() {
                    let request = ListPromptsRequest::with_param(params);
                    return self.next_page(request.into()).await;
                }
                definitions(peer.list_prompts(Some(params)).await.map_err(failed)?)
            }
            McpRequest::ListResources { .. } => self.list_resources(&request).await,
            McpRequest::ListResourceTemplates { .. } => self.list_templates(&request).await,
            McpRequest::Complete(_) => self.complete(&request).await,
            McpRequest::CallTool(_) => {
                let params: CallToolRequestParams = self.typed(&request)?;
                let caller = Caller {
                    peer,
                    listeners: &self.listeners,
                    progress,
                };
                let called = headers::call_tool(&caller, params, self.facts.is_legacy).await;
                match called.map_err(failed)? {
                    CallToolResponse::Complete(result) => json(result),
                    CallToolResponse::Task(task) => json(task),
                    CallToolResponse::InputRequired(questions) => json(questions),
                    _ => Err(unknown_result()),
                }
            }
            McpRequest::GetPrompt(_) => {
                let params: GetPromptRequestParams = self.typed(&request)?;
                match peer.get_prompt_once(params).await.map_err(failed)? {
                    GetPromptResponse::Complete(result) => json(result),
                    GetPromptResponse::InputRequired(questions) => json(questions),
                    _ => Err(unknown_result()),
                }
            }
            McpRequest::ReadResource { is_fresh: true, .. } => {
                let read = ReadResourceRequest::new(self.typed(&request)?);
                match direct::send(peer, read.into()).await.map_err(failed)? {
                    ServerResult::ReadResourceResult(result) => json(result),
                    ServerResult::InputRequiredResult(questions) => json(questions),
                    _ => Err(unknown_result()),
                }
            }
            McpRequest::ReadResource { .. } => {
                let params: ReadResourceRequestParams = self.typed(&request)?;
                match peer.read_resource_once(params).await.map_err(failed)? {
                    ReadResourceResponse::Complete(result) => json(result),
                    ReadResourceResponse::InputRequired(questions) => json(questions),
                    _ => Err(unknown_result()),
                }
            }
            // A wrong list or skill comes as a result of another kind. The caller says what is wrong with it.
            McpRequest::ListSkills { .. } => {
                let list = ListSkillsRequest::with_param(self.typed(&request)?);
                json(direct::send(peer, list.into()).await.map_err(failed)?)
            }
            McpRequest::GetSkill { .. } => {
                let get = GetSkillRequest::new(self.typed(&request)?);
                json(direct::send(peer, get.into()).await.map_err(failed)?)
            }
            McpRequest::Ping => {
                let ping = ClientRequest::PingRequest(PingRequest::default());
                Self::acknowledged(peer.send_request(ping).await)
            }
            McpRequest::SetLogLevel { .. } => {
                #[expect(
                    deprecated,
                    reason = "servers with an older protocol have no other way"
                )]
                let sent = peer.set_level(self.typed(&request)?).await;
                Self::acknowledged(sent)
            }
            McpRequest::GetTask { .. } => {
                let params: GetTaskParams = self.typed(&request)?;
                json(peer.get_task(params).await.map_err(failed)?)
            }
            McpRequest::UpdateTask { .. } => {
                Self::acknowledged(peer.update_task(self.typed(&request)?).await)
            }
            McpRequest::CancelTask { .. } => {
                Self::acknowledged(peer.cancel_task(self.typed(&request)?).await)
            }
        }
    }

    async fn list_resources(&self, request: &McpRequest) -> Result<JsonMap, McpError> {
        let request = ListResourcesRequest::with_param(self.typed(request)?);
        match direct::send(&self.peer, request.into()).await {
            Ok(ServerResult::ListResourcesResult(result)) => json(result),
            Ok(_) => Err(unknown_result()),
            Err(error) => Err(request_error(&error)),
        }
    }

    async fn list_templates(&self, request: &McpRequest) -> Result<JsonMap, McpError> {
        let request = ListResourceTemplatesRequest::with_param(self.typed(request)?);
        match direct::send(&self.peer, request.into()).await {
            Ok(ServerResult::ListResourceTemplatesResult(result)) => json(result),
            Ok(_) => Err(unknown_result()),
            Err(error) => Err(request_error(&error)),
        }
    }

    async fn complete(&self, request: &McpRequest) -> Result<JsonMap, McpError> {
        let request = CompleteRequest::new(self.typed(request)?);
        match direct::send(&self.peer, request.into()).await {
            Ok(ServerResult::CompleteResult(result)) => json(result),
            Ok(_) => Err(unknown_result()),
            Err(error) => Err(request_error(&error)),
        }
    }

    /// A page of a list after the first one. Only the first one may come from the memory of the SDK, as in Python.
    async fn next_page(&self, request: ClientRequest) -> Result<JsonMap, McpError> {
        match direct::send(&self.peer, request).await {
            Ok(ServerResult::ListToolsResult(page)) => definitions(page),
            Ok(ServerResult::ListPromptsResult(page)) => definitions(page),
            Ok(_) => Err(unknown_result()),
            Err(error) => {
                // The server can have forgotten the place that the first page names.
                self.peer.clear_response_cache().await;
                Err(request_error(&error))
            }
        }
    }

    /// The result of a request whose answer says only "done".
    fn acknowledged<T>(answer: Result<T, ServiceError>) -> Result<JsonMap, McpError> {
        match answer {
            Ok(_) => Ok(JsonMap::new()),
            Err(error) => Err(request_error(&error)),
        }
    }
}

fn unknown_result() -> McpError {
    McpError::Other("The server gave a result of an unknown kind.".into())
}

impl McpLink for SdkLink {
    fn facts(&self) -> &LinkFacts {
        &self.facts
    }

    fn request(&self, request: McpRequest) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(self.send_safely(request, None))
    }

    fn request_with_progress(
        &self,
        request: McpRequest,
        progress: CallProgress,
    ) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(self.send_safely(request, Some(progress)))
    }

    fn watch(&self) -> BoxFuture<'_, Result<Box<dyn ListWatch>, McpError>> {
        Box::pin(async move {
            let filter = SubscriptionFilter::builder()
                .tools_list_changed()
                .prompts_list_changed()
                .build();
            let watch = self.peer.listen(filter).await;
            let watch = watch.map_err(|error| request_error(&error))?;
            Ok(Box::new(SdkWatch(watch)) as Box<dyn ListWatch>)
        })
    }

    fn is_closed(&self) -> bool {
        self.peer.is_transport_closed()
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let stop = self
                .stop
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(stop) = stop {
                stop.cancel();
            }
            if let Some(mut service) = self.service.lock().await.take() {
                // The task of the SDK can only fail by a panic of its own. The connection is gone then too.
                let _ = service.close_with_timeout(CLOSE_TIME).await;
            }
        })
    }
}

struct SdkWatch(Subscription);

impl ListWatch for SdkWatch {
    fn next(&mut self) -> BoxFuture<'_, Option<Notice>> {
        Box::pin(async move {
            loop {
                match self.0.next().await {
                    Ok(Some(ServerNotification::ToolListChangedNotification(_))) => {
                        return Some(Notice::ToolsChanged);
                    }
                    Ok(Some(ServerNotification::PromptListChangedNotification(_))) => {
                        return Some(Notice::PromptsChanged);
                    }
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => return None,
                }
            }
        })
    }

    fn close(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // The connection can be gone already. Then the stream is gone too.
            let _ = self.0.cancel().await;
        })
    }
}
