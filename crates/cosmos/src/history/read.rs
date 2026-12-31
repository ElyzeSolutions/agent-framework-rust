//! Loads messages.

use agent_framework_core::Session;
use agent_framework_core::types::{Message, Result, Role};

use super::CosmosHistory;
use super::document::{Stored, Target, read_message};
use crate::{Container, CosmosError};

impl CosmosHistory {
    pub(super) async fn read_messages(&self, session: &Session) -> Result<Vec<Message>> {
        let target = self.target(session)?;
        let container = self.open().await?;
        if let Some(count) = self.max_messages {
            let newest = newest(&*container, &target, count).await?;
            let messages = newest.into_iter().filter_map(|stored| stored.message);
            // The call can be older than the limit. A model refuses a result without its call.
            return Ok(messages
                .skip_while(|message| message.role == Role::TOOL)
                .collect());
        }
        let query = target.query("c.message, c.exact_numbers", " ORDER BY c.sort_key ASC");
        let found = container.query(&query).await?;
        Ok(found.iter().filter_map(read_message).collect())
    }
}

/// The newest documents, the oldest one of them first.
pub(super) async fn newest(
    container: &dyn Container,
    target: &Target,
    count: usize,
) -> Result<Vec<Stored>, CosmosError> {
    let select = format!("TOP {count} {}", Stored::FIELDS);
    let query = target.query(&select, " ORDER BY c.sort_key DESC");
    let found = container.query(&query).await?;
    let mut stored: Vec<_> = found.iter().map(Stored::read).collect();
    let is_ordered = stored
        .windows(2)
        .all(|pair| matches!(pair, [a, b] if a.sort_key > b.sort_key));
    if is_ordered {
        stored.reverse();
        return Ok(stored);
    }
    // The Python version writes neighbours that the service keeps as equal numbers. Backwards, their order is not known. So read
    // everything forwards, as the Python version does.
    let query = target.query(Stored::FIELDS, " ORDER BY c.sort_key ASC");
    let found = container.query(&query).await?;
    let skipped = found.len().saturating_sub(count);
    Ok(found.iter().skip(skipped).map(Stored::read).collect())
}
