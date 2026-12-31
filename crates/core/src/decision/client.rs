//! The contract of a decision client.

use std::fmt;

use agent_framework_types::{Result, ShownUri};

use super::{DecisionKind, DecisionOptions, DecisionRequest, DecisionResponse};
use crate::BoxFuture;

/// Answers closed questions.
///
/// ```
/// use agent_framework_core::BoxFuture;
/// use agent_framework_core::decision::{
///     DecisionAnswer, DecisionClient, DecisionOptions, DecisionRequest, DecisionResponse,
/// };
/// use agent_framework_core::types::Result;
///
/// /// Does not know anything, so each question gets 50 %. Good enough for a test.
/// struct Coin;
///
/// impl DecisionClient for Coin {
///     fn decide<'a>(
///         &'a self,
///         request: &'a DecisionRequest,
///         _options: &'a DecisionOptions,
///     ) -> BoxFuture<'a, Result<DecisionResponse>> {
///         Box::pin(async move {
///             let answers = request.questions().iter();
///             let answers = answers.map(|question| DecisionAnswer::binary(&question.id, 0.5));
///             Ok(DecisionResponse::new(answers.collect::<Result<_>>()?))
///         })
///     }
/// }
/// ```
pub trait DecisionClient: Send + Sync {
    /// Gives the answers to the questions. A question can stay without an answer: then
    /// [`DecisionValue::Unanswered`](super::DecisionValue::Unanswered) says so.
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>>;

    /// What the client is, for traces and for a program that chooses a client.
    fn info(&self) -> DecisionClientInfo {
        DecisionClientInfo::default()
    }
}

/// What a decision client is.
#[derive(Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecisionClientInfo {
    /// The name of the provider, for example `openai`.
    pub provider: Option<String>,
    /// The address of the service.
    pub url: Option<String>,
    /// The model for a request without one.
    pub default_model: Option<String>,
    /// The questions that the client can answer. `None`: the client does not know it. That is not the same as an empty list.
    pub supported_kinds: Option<Vec<DecisionKind>>,
}

/// An address can have a user or a query, and these can be a secret.
impl fmt::Debug for DecisionClientInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionClientInfo")
            .field("provider", &self.provider)
            .field("url", &self.url.as_deref().map(ShownUri))
            .field("default_model", &self.default_model)
            .field("supported_kinds", &self.supported_kinds)
            .finish()
    }
}

impl DecisionClientInfo {
    /// Only the name of the provider.
    pub fn new(provider: impl Into<String>) -> Self {
        Self {
            provider: Some(provider.into()),
            ..Self::default()
        }
    }

    /// Sets the address of the service.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Sets the model for a request without one.
    #[must_use]
    pub fn default_model(mut self, model: impl Into<String>) -> Self {
        self.default_model = Some(model.into());
        self
    }

    /// Sets the questions that the client can answer. Each kind counts once.
    #[must_use]
    pub fn supported_kinds(mut self, kinds: impl IntoIterator<Item = DecisionKind>) -> Self {
        let mut known = Vec::new();
        for kind in kinds {
            if !known.contains(&kind) {
                known.push(kind);
            }
        }
        self.supported_kinds = Some(known);
        self
    }
}
