//! The calls to another agent.

use a2a::{
    A2AError, GetTaskRequest, SendMessageConfiguration, SendMessageRequest, SendMessageResponse,
    StreamResponse, SubscribeToTaskRequest, Task, error_code,
};
use a2a_client::{A2AClient, Transport};
use agent_framework_core::telemetry::log_private;
use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};

/// A client for each kind of connection.
pub(super) type Client = A2AClient<Box<dyn Transport>>;

/// How much of the text of another agent an error shows.
const SHOWN: usize = 2000;

/// What a run asks for.
pub(super) enum Call {
    /// A new message.
    Send(Box<SendMessageRequest>),
    /// The rest of a task that works already.
    Follow(String),
}

/// The items of one answer.
pub(super) struct Items {
    items: BoxStream<'static, Result<StreamResponse, A2AError>>,
    /// The task that this run follows, until the first item came.
    followed: Option<String>,
}

impl Items {
    /// Asks the other agent.
    pub(super) async fn open(
        client: &Client,
        call: Call,
        is_streamed: bool,
        background: bool,
    ) -> Result<Self> {
        let (opened, followed) = match call {
            Call::Follow(id) => {
                let request = SubscribeToTaskRequest {
                    id: id.clone(),
                    tenant: None,
                };
                (client.subscribe_to_task(&request).await, Some(id))
            }
            Call::Send(request) if is_streamed => {
                match client.send_streaming_message(&request).await {
                    // The agent did nothing with the message yet, so it can go again.
                    Err(error) if is_unsupported(&error) => {
                        tracing::debug!("the agent does not stream; it gets the message again");
                        (send_whole(client, *request, background).await, None)
                    }
                    opened => (opened, None),
                }
            }
            Call::Send(request) => (send_whole(client, *request, background).await, None),
        };
        // An error of a followed task goes the same way as one inside of the stream.
        let items = match opened {
            Ok(items) => items,
            Err(error) => stream::iter([Err(error)]).boxed(),
        };
        Ok(Self { items, followed })
    }

    /// The next item.
    pub(super) async fn next(&mut self, client: &Client) -> Result<Option<StreamResponse>> {
        match self.items.next().await {
            None => Ok(None),
            Some(Ok(item)) => {
                self.followed = None;
                Ok(Some(item))
            }
            Some(Err(error)) => {
                let task_id = self.followed.take().filter(|_| is_unsupported(&error));
                let Some(task_id) = task_id else {
                    return Err(failed(error));
                };
                tracing::warn!("Streaming continuation failed; fetching the task instead.");
                tracing::trace!(
                    task_id,
                    error = %log_private(&error.message),
                    "the agent refused to stream"
                );
                // The old connection ends before the new call.
                self.items = stream::empty().boxed();
                get_task(client, task_id)
                    .await
                    .map(StreamResponse::Task)
                    .map(Some)
            }
        }
    }
}

/// Reads a task one time.
pub(super) async fn get_task(client: &Client, id: String) -> Result<Task> {
    let request = GetTaskRequest {
        id,
        history_length: None,
        tenant: None,
    };
    client.get_task(&request).await.map_err(failed)
}

async fn send_whole(
    client: &Client,
    mut request: SendMessageRequest,
    background: bool,
) -> Result<BoxStream<'static, Result<StreamResponse, A2AError>>, A2AError> {
    if background {
        request.configuration = Some(SendMessageConfiguration {
            accepted_output_modes: None,
            task_push_notification_config: None,
            history_length: None,
            return_immediately: Some(true),
        });
    }
    let answer = match client.send_message(&request).await? {
        SendMessageResponse::Task(task) => StreamResponse::Task(task),
        SendMessageResponse::Message(message) => StreamResponse::Message(message),
    };
    Ok(stream::iter([Ok(answer)]).boxed())
}

/// The agent does not have this operation, or the task ended already.
fn is_unsupported(error: &A2AError) -> bool {
    error.code == error_code::UNSUPPORTED_OPERATION
}

/// An error without the parts of an address that can hold a key: the HTTP client writes the whole address into its errors, and errors
/// go into logs.
pub(super) fn without_keys(mut error: A2AError) -> A2AError {
    let is_end = |letter: char| letter.is_whitespace() || "()<>\"'`".contains(letter);
    if error.message.contains("://") {
        let pieces = error.message.split_inclusive(is_end);
        let shown = pieces.map(|piece| {
            let end = piece.find(is_end).unwrap_or(piece.len());
            let (address, end) = piece.split_at(end);
            if !address.contains("://") {
                return piece.to_owned();
            }
            let quoted = format!("{:?}", ShownUri(address));
            quoted.trim_matches('"').to_owned() + end
        });
        error.message = shown.collect();
    }
    error
}

/// An error of the protocol as one of the framework. [`Error::downcast_ref`] gives the [`A2AError`] back.
pub(super) fn failed(error: A2AError) -> Error {
    let error = without_keys(error);
    let kind = match error.code {
        error_code::INVALID_PARAMS | error_code::INVALID_REQUEST | error_code::TASK_NOT_FOUND => {
            ErrorKind::AgentInvalidRequest
        }
        error_code::INVALID_AGENT_RESPONSE | error_code::PARSE_ERROR => {
            ErrorKind::AgentInvalidResponse
        }
        _ => ErrorKind::Agent,
    };
    // The other agent wrote the text, and it can be a whole page.
    let text: String = error.message.chars().take(SHOWN).collect();
    Error::new(kind, format!("The A2A agent failed: {text}")).with_source(error)
}
