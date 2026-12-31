//! A part behind an `Arc` or a `Box` is still this part, so a builder takes a value and a shared one in the same method.

use std::any::Any;
use std::sync::Arc;

use agent_framework_transcript::{MessageList, Tokenizer};
use agent_framework_types::{Content, Error, Result};

use crate::decision::{
    DecisionClient, DecisionClientInfo, DecisionOptions, DecisionRequest, DecisionResponse,
};
use crate::embedding::{EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings};
use crate::{
    Agent, AgentInfo, AgentSetup, AgentStream, BoxFuture, ChatClient, ChatOptions, ChatRequest,
    ChatStream, ClientInfo, CompactionContext, CompactionStrategy, ContextProvider, FinishedTurn,
    History, HostNote, OwnState, PreparedCompaction, RunRequest, Session, StateId, Tool,
    ToolSource, Turn, Values,
};

/// Puts a value into an `Arc`. An `Arc` of the wanted type stays the same one and gets no second one around it.
///
/// A builder uses it for a parameter such as `impl ChatClient + 'static`.
///
/// ```
/// use std::fmt::Display;
/// use std::sync::Arc;
///
/// use agent_framework_core::share;
///
/// let new: Arc<dyn Display> = share("text", |it| it);
/// let same: Arc<dyn Display> = share(Arc::clone(&new), |it| it);
/// assert!(Arc::ptr_eq(&new, &same));
/// ```
pub fn share<T: 'static, D: ?Sized + 'static>(value: T, widen: fn(Arc<T>) -> Arc<D>) -> Arc<D> {
    match (&value as &dyn Any).downcast_ref::<Arc<D>>() {
        Some(shared) => Arc::clone(shared),
        None => widen(Arc::new(value)),
    }
}

/// Passes each call on to the part inside. The lint makes a new method with a default an error here, because it would get lost.
macro_rules! pass_on {
    ($($pointer:ident)*) => {$(
        #[deny(clippy::missing_trait_methods)]
        impl<C: ChatClient + ?Sized> ChatClient for $pointer<C> {
            fn info(&self) -> &ClientInfo {
                (**self).info()
            }

            fn respond(&self, request: ChatRequest) -> ChatStream {
                (**self).respond(request)
            }

            fn web_search_tool(&self) -> Option<Tool> {
                (**self).web_search_tool()
            }

            fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
                (**self).shell_tool(tool)
            }

            fn close(&self) -> BoxFuture<'_, Result<()>> {
                (**self).close()
            }
        }

        #[deny(clippy::missing_trait_methods)]
        impl<A: Agent + ?Sized> Agent for $pointer<A> {
            fn info(&self) -> &AgentInfo {
                (**self).info()
            }

            fn tools(&self) -> Vec<Tool> {
                (**self).tools()
            }

            fn respond(&self, request: RunRequest) -> AgentStream {
                (**self).respond(request)
            }

            fn session_keys(&self) -> Vec<String> {
                (**self).session_keys()
            }

            fn approval_keys(&self) -> Vec<String> {
                (**self).approval_keys()
            }

            fn provider_keys(&self) -> Vec<String> {
                (**self).provider_keys()
            }

            fn state_ids(&self) -> Vec<StateId> {
                (**self).state_ids()
            }

            fn keeps_state(&self) -> bool {
                (**self).keeps_state()
            }

            fn own_state(&self) -> Option<&dyn OwnState> {
                (**self).own_state()
            }

            fn setup(&self) -> Option<AgentSetup> {
                (**self).setup()
            }

            fn runs_middleware(&self) -> bool {
                (**self).runs_middleware()
            }

            fn history_keys(&self) -> Vec<String> {
                (**self).history_keys()
            }

            fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
                (**self).service_keeps(options)
            }

            fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
                (**self).note(session, note)
            }
        }

        #[deny(clippy::missing_trait_methods)]
        impl<P: ContextProvider + ?Sized> ContextProvider for $pointer<P> {
            fn id(&self) -> &str {
                (**self).id()
            }

            fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
                (**self).before_run(turn)
            }

            fn context_ready(&self, turn: &mut Turn, messages: &MessageList) -> Result<()> {
                (**self).context_ready(turn, messages)
            }

            fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
                (**self).after_run(turn)
            }

            fn run_failed<'a>(
                &'a self,
                turn: &'a FinishedTurn,
                error: &'a Error,
            ) -> BoxFuture<'a, ()> {
                (**self).run_failed(turn, error)
            }

            fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
                (**self).note(session, note)
            }

            fn once_per_turn(&self) -> bool {
                (**self).once_per_turn()
            }

            fn state_ids(&self) -> Vec<StateId> {
                (**self).state_ids()
            }

            fn as_history(&self) -> Option<&History> {
                (**self).as_history()
            }
        }

        #[deny(clippy::missing_trait_methods)]
        impl<S: ToolSource + ?Sized> ToolSource for $pointer<S> {
            fn tools<'a>(
                &'a self,
                values: &'a Values,
                session: Option<&'a Session>,
            ) -> BoxFuture<'a, Result<Vec<Tool>>> {
                (**self).tools(values, session)
            }

            fn known_tools(&self) -> Vec<Tool> {
                (**self).known_tools()
            }

            fn open(&self) -> BoxFuture<'_, Result<()>> {
                (**self).open()
            }

            fn close(&self) -> BoxFuture<'_, Result<()>> {
                (**self).close()
            }
        }

        #[deny(clippy::missing_trait_methods)]
        impl<S: CompactionStrategy + ?Sized> CompactionStrategy for $pointer<S> {
            fn name(&self) -> &str {
                (**self).name()
            }

            fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
                (**self).compact(messages)
            }

            fn compact_with<'a>(
                &'a self,
                messages: &'a mut MessageList,
                context: &'a CompactionContext,
            ) -> BoxFuture<'a, Result<bool>> {
                (**self).compact_with(messages, context)
            }

            fn prepare<'a>(
                &'a self,
                messages: MessageList,
                context: &'a CompactionContext,
            ) -> BoxFuture<'a, Result<Option<PreparedCompaction>>> {
                (**self).prepare(messages, context)
            }

            fn apply(&self, prepared: &PreparedCompaction, messages: &mut MessageList) -> bool {
                (**self).apply(prepared, messages)
            }

            fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
                (**self).tokenizer()
            }

            fn requires_client_managed_history(&self) -> bool {
                (**self).requires_client_managed_history()
            }

            fn trigger_tool(&self) -> Option<Tool> {
                (**self).trigger_tool()
            }
        }

        #[deny(clippy::missing_trait_methods)]
        impl<T: EmbeddingClient + ?Sized> EmbeddingClient for $pointer<T> {
            fn embed<'a>(
                &'a self,
                inputs: &'a [Content],
                options: &'a EmbeddingOptions,
            ) -> BoxFuture<'a, Result<Embeddings>> {
                (**self).embed(inputs, options)
            }

            fn info(&self) -> EmbeddingClientInfo {
                (**self).info()
            }
        }

        #[deny(clippy::missing_trait_methods)]
        impl<T: DecisionClient + ?Sized> DecisionClient for $pointer<T> {
            fn decide<'a>(
                &'a self,
                request: &'a DecisionRequest,
                options: &'a DecisionOptions,
            ) -> BoxFuture<'a, Result<DecisionResponse>> {
                (**self).decide(request, options)
            }

            fn info(&self) -> DecisionClientInfo {
                (**self).info()
            }
        }
    )*};
}

pass_on!(Arc Box);
