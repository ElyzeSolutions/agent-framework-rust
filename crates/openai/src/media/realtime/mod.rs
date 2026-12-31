//! The Realtime API: live sessions over a web socket.

mod items;
mod read;
mod session;
mod write;

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_media::ServiceInfo;
use agent_framework_media::realtime::{
    RealtimeClient, RealtimeOptions, RealtimeRequest, RealtimeSession, SessionKind,
};
use http::Method;

use super::client;
use super::connection::{Call, Connection, until_stop};
use crate::client::Api;
use session::Session;

/// The settings of the Realtime API.
static REALTIME: Api = Api {
    openai_models: &["OPENAI_REALTIME_MODEL"],
    azure_models: &["AZURE_OPENAI_REALTIME_MODEL"],
    azure_version: "v1",
    by_deployment: false,
};

/// Opens live sessions with the Realtime API. A clone is the same client.
///
/// ```no_run
/// use agent_framework_media::realtime::{
///     ClientMessage, RealtimeClient as _, RealtimeOptions, RealtimeRequest, ServerBody,
/// };
/// use agent_framework_openai::media::OpenAiRealtimeClient;
/// use futures_util::TryStreamExt as _;
///
/// # async fn run(sound: agent_framework_core::types::Content) -> Result<(), agent_framework_core::types::Error> {
/// // The model and the key come from OPENAI_REALTIME_MODEL and OPENAI_API_KEY.
/// let client = OpenAiRealtimeClient::from_environment()?;
/// let options = RealtimeOptions {
///     instructions: Some("Answer in one sentence.".to_owned()),
///     ..RealtimeOptions::default()
/// };
/// let session = client.open(RealtimeRequest::new(options)).await?;
/// session.send(ClientMessage::append_audio(sound)).await?;
/// let mut messages = session.receive();
/// while let Some(message) = messages.try_next().await? {
///     if let ServerBody::Said(said) = message.body {
///         print!("{}", said.text.unwrap_or_default());
///     }
/// }
/// # Ok(())
/// # }
/// ```
///
/// The ready transport needs the feature `realtime`. A transport of your own needs its own
/// [`connect`](agent_framework_transport::Transport::connect).
#[derive(Clone)]
pub struct OpenAiRealtimeClient(Arc<Connection>);

/// What a builder has only for the Realtime API.
#[derive(Debug, Default)]
pub struct RealtimeApi(());

client!(
    OpenAiRealtimeClient,
    OpenAiRealtimeClientBuilder,
    RealtimeApi,
    &REALTIME,
    "run the live session"
);

impl OpenAiRealtimeClientBuilder {
    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiRealtimeClient> {
        Ok(OpenAiRealtimeClient(self.open()?.0))
    }
}

impl RealtimeClient for OpenAiRealtimeClient {
    fn info(&self) -> &ServiceInfo {
        &self.0.info
    }

    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        Box::pin(async move {
            let stop = request.call.stop.clone();
            let session = until_stop(&stop, open(&self.0, request)).await?;
            Ok(Arc::new(session) as Arc<dyn RealtimeSession>)
        })
    }
}

async fn open(connection: &Arc<Connection>, request: RealtimeRequest) -> Result<Session> {
    let RealtimeRequest { options, call } = request;
    let own = options.as_ref();
    let is_transcription = own.is_some_and(|own| own.kind == SessionKind::TRANSCRIPTION);
    let query = if is_transcription {
        // The model that writes is an option of the session.
        ("intent".to_owned(), "transcription".to_owned())
    } else {
        let model = connection.model(own.and_then(|own| own.model.as_deref()))?;
        ("model".to_owned(), model.to_owned())
    };
    let nothing = JsonMap::new();
    let about = Call::new(own.map_or(&nothing, |own| &own.extra), &call);
    let request = connection.ask(Method::GET, "realtime", vec![query], about)?;
    let socket = connection.sender.connect(request).await;
    let socket = socket.map_err(|error| connection.explain(error))?;
    let session = Session::new(Arc::clone(connection), socket, call.stop);
    if let Some(options) = &options {
        session.start(options).await?;
    }
    Ok(session)
}

/// The options of a new session, with the model that its address names.
fn sent_model(options: &RealtimeOptions) -> RealtimeOptions {
    RealtimeOptions {
        model: None,
        ..options.clone()
    }
}
