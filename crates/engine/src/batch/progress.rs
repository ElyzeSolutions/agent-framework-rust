//! Shows the reader of the run how far its tools are.

use agent_framework_core::types::{ChatResponseUpdate, Content, FunctionCall, ToolProgress};
use agent_framework_core::{Progress, ProgressReader};
use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;
use serde_json::Value;

use crate::drive::Out;

/// Reads the progress of one call.
pub(super) struct Follower {
    id: String,
    call_id: String,
    reader: ProgressReader,
}

impl Follower {
    /// Hears everything that the tool says from now on.
    pub(super) fn new(call: &Content, progress: &Progress) -> Self {
        let call = call.as_function_call();
        let part = |read: fn(&FunctionCall) -> String| call.map_or_default(read);
        Self {
            id: part(|call| call.id.clone().unwrap_or_default()),
            call_id: part(|call| call.call_id.clone()),
            reader: progress.reader(),
        }
    }

    /// The next value. `None`: the call ended, and its last value was read.
    async fn next(mut self) -> Option<(Self, Value)> {
        let value = self.reader.next().await?;
        Some((self, value))
    }
}

/// Shows the values until all calls ended. Only this waits for the reader: the tools go on, and a value that nobody has read yet makes
/// place for a newer one of the same call.
///
/// The values go only to the reader. The answer, the session and the model never have them.
pub(super) async fn show(followers: Vec<Follower>, out: &Out) {
    // It gives the calls in the order in which they said something.
    let mut waiting: FuturesUnordered<_> = followers.into_iter().map(Follower::next).collect();
    while let Some(next) = waiting.next().await {
        let Some((follower, value)) = next else {
            continue;
        };
        let progress = ToolProgress::new(&follower.id, &follower.call_id, value);
        waiting.push(follower.next());
        let update = ChatResponseUpdate {
            progress: Some(progress),
            ..ChatResponseUpdate::default()
        };
        out.send(update).await;
    }
}
