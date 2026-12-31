//! The entry of the loop.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient, StopToken};

use crate::run::Run;
use crate::{LoopConfig, LoopRequest, LoopStream, drive};

/// Runs a model with its tools until it gives an answer or needs somebody.
///
/// ```
/// use agent_framework_core::{ChatClient, ChatOptions, types::Message};
/// use agent_framework_engine::{LoopConfig, LoopRequest, ToolLoop};
///
/// # async fn example(client: impl ChatClient + 'static) -> agent_framework_core::types::Result<()> {
/// let tool_loop = ToolLoop::new(client, LoopConfig::default())?;
/// let request = LoopRequest::new(vec![Message::user("Hello")], ChatOptions::default());
/// let answer = tool_loop.run(request).finish().await?;
/// assert!(!answer.response.messages.is_empty());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct ToolLoop {
    client: Arc<dyn ChatClient>,
    config: Arc<LoopConfig>,
}

impl ToolLoop {
    /// A loop around a client.
    ///
    /// # Errors
    ///
    /// A setting makes no sense. See [`LoopConfig::validate`].
    pub fn new(client: impl ChatClient + 'static, config: LoopConfig) -> Result<Self> {
        Self::from_shared(Arc::new(client), config)
    }

    /// A loop around a client that other parts use too.
    ///
    /// # Errors
    ///
    /// A setting makes no sense. See [`LoopConfig::validate`].
    pub fn from_shared(client: Arc<dyn ChatClient>, config: LoopConfig) -> Result<Self> {
        config.validate()?;
        Ok(Self {
            client,
            config: Arc::new(config),
        })
    }

    /// The client.
    #[must_use]
    pub fn client(&self) -> &Arc<dyn ChatClient> {
        &self.client
    }

    /// The same loop around another client.
    #[must_use]
    pub fn with_client(&self, client: Arc<dyn ChatClient>) -> Self {
        Self {
            client,
            config: Arc::clone(&self.config),
        }
    }

    /// The settings.
    #[must_use]
    pub fn config(&self) -> &LoopConfig {
        &self.config
    }

    /// Starts a run. Nothing happens before the first read.
    ///
    /// The stream sends each update at once and waits until the reader wants more. For the whole answer, use
    /// [`finish`](agent_framework_core::ResponseStream::finish).
    ///
    /// An error of the stream has a [`PartialRun`](agent_framework_core::PartialRun) as a detail when the run had asked the model:
    /// the messages and the tokens so far. A dropped stream stops all work at once. A stopped one ends in order.
    pub fn run(&self, request: LoopRequest) -> LoopStream {
        let (client, config) = (Arc::clone(&self.client), Arc::clone(&self.config));
        // The stream has a token of its own. A reader that closes it must not stop other work under the token of the caller.
        let stop = StopToken::new();
        let caller = request.stop.clone();
        let own = stop.clone();
        let mut stream = LoopStream::generate_with(stop, move |out| async move {
            drive::drive(Run::new(client, config, request, own)?, out).await
        });
        stream.follow(&caller);
        stream
    }
}
