//! Decides whether messages are allowed.

mod content;
mod requests;
mod scopes;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, Message, Result};
use agent_framework_core::{BoxFuture, Clock, SystemClock};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tracing::warn;

use crate::jobs::Jobs;
use crate::model::{
    Activity, ContentActivitiesRequest, DlpActionInfo, ProcessContentRequest,
    ProcessContentResponse, ProtectionScopeActivities, ProtectionScopeState,
    ProtectionScopesRequest, ProtectionScopesResponse,
};
use crate::{
    MemoryCache, PurviewCache, PurviewChatPolicyMiddleware, PurviewClient, PurviewFailure,
    PurviewPolicyMiddleware, PurviewSettings, scopes_key,
};
use requests::{Question, requests};
use scopes::applicable;

/// What a check says about messages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// A policy forbids the messages.
    pub is_blocked: bool,
    /// The person that the messages belong to. The check of the answer uses the same person.
    pub user_id: Option<String>,
}

/// Checks messages against policies. The middleware needs only this part, so a test can use another one.
pub trait PolicyCheck: Send + Sync {
    /// Checks messages.
    ///
    /// `session_id` is the id of the conversation in the records of the service. `user_id` is the person, when the credential does not
    /// say one; without both, each message must name its person.
    fn check<'a>(
        &'a self,
        messages: &'a [&'a Message],
        activity: &'a Activity,
        session_id: Option<&'a str>,
        user_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Verdict>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: PolicyCheck + ?Sized> PolicyCheck for Arc<T> {
    fn check<'a>(
        &'a self,
        messages: &'a [&'a Message],
        activity: &'a Activity,
        session_id: Option<&'a str>,
        user_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Verdict>> {
        (**self).check(messages, activity, session_id, user_id)
    }
}

/// Checks messages with Purview. A copy has the same cache and the same work in the background.
///
/// The first message of a person waits for a decision of the service, and the scopes of the person are read in the background. When no
/// scope is for the application, later messages do not wait: the service gets only a record of them.
#[derive(Clone)]
pub struct PurviewProcessor {
    client: PurviewClient,
    settings: Arc<PurviewSettings>,
    cache: Arc<dyn PurviewCache>,
    clock: Arc<dyn Clock>,
    jobs: Arc<Jobs>,
}

impl PurviewProcessor {
    /// Checks with this client. The cache is in memory.
    #[must_use]
    pub fn new(client: PurviewClient, settings: PurviewSettings) -> Self {
        Self {
            client,
            cache: Arc::new(MemoryCache::new(settings.cache_bytes)),
            clock: Arc::new(SystemClock),
            jobs: Arc::new(Jobs::new(settings.running_jobs, settings.waiting_jobs)),
            settings: Arc::new(settings),
        }
    }

    /// Uses another cache.
    #[must_use]
    pub fn with_cache(mut self, cache: impl PurviewCache + 'static) -> Self {
        self.cache = Arc::new(cache);
        self
    }

    /// Uses another clock.
    #[must_use]
    pub fn with_clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// A middleware for an agent.
    #[must_use]
    pub fn agent_middleware(&self) -> PurviewPolicyMiddleware {
        PurviewPolicyMiddleware::from_shared(Arc::new(self.clone()), Arc::clone(&self.settings))
    }

    /// A middleware for model calls.
    #[must_use]
    pub fn chat_middleware(&self) -> PurviewChatPolicyMiddleware {
        PurviewChatPolicyMiddleware::from_shared(Arc::new(self.clone()), Arc::clone(&self.settings))
    }

    /// Waits for the work in the background.
    pub async fn finish(&self) {
        self.jobs.finish().await;
    }

    /// Takes no more work for the background and waits for the rest. Call it before your program ends, so that no record is lost.
    pub async fn shut_down(&self) {
        self.jobs.close();
        self.jobs.finish().await;
    }

    async fn check_messages(&self, question: Question<'_>) -> Result<Verdict> {
        let tenant = self.settings.tenant_id.as_deref();
        let token = self.client.token_info(tenant).await?;
        let (requests, user_id) = requests(&question, &self.settings, &token, self.clock.wall())?;
        let mut is_blocked = false;
        for request in requests {
            // One reason is enough. The rest of the messages goes nowhere.
            if self.is_forbidden(request).await? {
                is_blocked = true;
                break;
            }
        }
        Ok(Verdict {
            is_blocked,
            user_id: Some(user_id),
        })
    }

    async fn is_forbidden(&self, mut request: ProcessContentRequest) -> Result<bool> {
        let no_payment = payment_key(&request.tenant_id);
        if let Some(message) = self.cached::<String>(&no_payment).await {
            return Err(PurviewFailure::PaymentRequired.error(message));
        }
        let ask = scopes_request(&request);
        let key = scopes_key(&ask);
        let Some(known) = self.cached::<ProtectionScopesResponse>(&key).await else {
            request.process_inline = true;
            let refresh = self.clone().refresh(ask, key.clone(), request.clone());
            if let Err(error) = self.jobs.start(refresh) {
                // This content waits for its own decision, so it does not need the scopes.
                warn!(error = %log_text(&error), "the scopes of Purview are not refreshed");
            }
            return self.asks_to_block(&request, &key).await;
        };
        let found = applies(&request, &known);
        request.scope_identifier = known.scope_identifier.filter(|id| !id.is_empty());
        if !found.applies {
            self.jobs.start(self.clone().record(request.into()))?;
            return Ok(false);
        }
        if !found.is_inline {
            self.jobs.start(self.clone().process_later(request, key))?;
            // The service looks at the content later, but a block that is known already counts now.
            return Ok(found.is_blocked);
        }
        request.process_inline = true;
        // The service gets each content, also when the answer is known already.
        Ok(self.asks_to_block(&request, &key).await? || found.is_blocked)
    }

    /// Waits for the decision of the service.
    async fn asks_to_block(&self, request: &ProcessContentRequest, key: &str) -> Result<bool> {
        let response = self.client.process_content(request).await?;
        if is_modified(request, &response) {
            self.forget(key).await;
        }
        Ok(response
            .policy_actions
            .iter()
            .any(DlpActionInfo::is_blocking))
    }

    /// Reads the scopes of a person for the next messages.
    async fn refresh(
        self,
        ask: ProtectionScopesRequest,
        key: String,
        request: ProcessContentRequest,
    ) {
        match self.client.protection_scopes(&ask).await {
            Ok(scopes) => {
                match serde_json::to_value(&scopes) {
                    Ok(value) => self.keep(&key, value).await,
                    Err(error) => {
                        warn!(error = %log_text(&error), "the scopes of Purview have no JSON form");
                    }
                }
                if !applies(&request, &scopes).applies {
                    self.record(request.into()).await;
                }
            }
            Err(error) => {
                if PurviewFailure::of(&error) == Some(PurviewFailure::PaymentRequired) {
                    let key = payment_key(&ask.tenant_id);
                    self.keep(&key, json!(error.to_string())).await;
                }
                warn!(error = %log_text(&error), "the scopes of Purview are not refreshed");
            }
        }
    }

    /// Lets the service look at a content that does not wait.
    async fn process_later(self, request: ProcessContentRequest, key: String) {
        let mut result = self.client.process_content(&request).await;
        if let Ok(response) = &result
            && is_modified(&request, response)
        {
            self.forget(&key).await;
            result = self.client.process_content(&request).await;
        }
        if let Err(error) = result {
            warn!(error = %log_text(&error), "Purview did not process a content in the background");
        }
    }

    /// Writes a record of a content that no scope is for.
    async fn record(self, request: ContentActivitiesRequest) {
        match self.client.send_content_activities(&request).await {
            Ok(response) => {
                if let Some(error) = response.error {
                    let code = error.code.unwrap_or_default();
                    warn!(code, "Purview did not write a record");
                }
            }
            Err(error) => warn!(error = %log_text(&error), "Purview did not write a record"),
        }
    }

    /// A value that nobody can read counts as missing: then the service decides.
    async fn cached<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let value = match self.cache.get(key).await {
            Ok(value) => value?,
            Err(error) => {
                warn!(error = %log_text(&error), "the cache of Purview cannot be read");
                return None;
            }
        };
        let value = serde_json::from_value(value);
        value
            .inspect_err(|_| warn!("the cache of Purview has a value that nobody can read"))
            .ok()
    }

    async fn keep(&self, key: &str, value: Value) {
        let kept = self.cache.set(key, value, self.settings.cache_time).await;
        log_cache(kept);
    }

    async fn forget(&self, key: &str) {
        log_cache(self.cache.remove(key).await);
    }
}

fn log_cache(result: Result<(), Error>) {
    if let Err(error) = result {
        warn!(error = %log_text(&error), "the cache of Purview cannot be changed");
    }
}

fn payment_key(tenant_id: &str) -> String {
    format!("purview:payment_required:{tenant_id}")
}

fn is_modified(request: &ProcessContentRequest, response: &ProcessContentResponse) -> bool {
    request.scope_identifier.is_some()
        && response.protection_scope_state == Some(ProtectionScopeState::MODIFIED)
}

fn applies(
    request: &ProcessContentRequest,
    scopes: &ProtectionScopesResponse,
) -> scopes::Applicable {
    let content = &request.content;
    let activity = ProtectionScopeActivities::from(&content.activity_metadata.activity);
    let location = &content.protected_app_metadata.application_location;
    applicable(&scopes.scopes, activity, location)
}

fn scopes_request(request: &ProcessContentRequest) -> ProtectionScopesRequest {
    let content = &request.content;
    let activity = &content.activity_metadata.activity;
    let mut ask = ProtectionScopesRequest::new(&request.user_id, &request.tenant_id);
    ask.activities = Some(activity.into());
    ask.locations = vec![content.protected_app_metadata.application_location.clone()];
    ask.device_metadata = Some(content.device_metadata.clone());
    ask.integrated_app_metadata = Some(content.integrated_app_metadata.clone());
    ask.correlation_id.clone_from(&request.correlation_id);
    ask
}

impl PolicyCheck for PurviewProcessor {
    fn check<'a>(
        &'a self,
        messages: &'a [&'a Message],
        activity: &'a Activity,
        session_id: Option<&'a str>,
        user_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Verdict>> {
        Box::pin(self.check_messages(Question {
            messages,
            activity,
            session_id,
            user_id,
        }))
    }
}

impl fmt::Debug for PurviewProcessor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PurviewProcessor")
            .field("client", &self.client)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}
