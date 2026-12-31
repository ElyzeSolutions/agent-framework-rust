//! The end of a conversation that nobody uses.

use agent_framework_core::types::Result;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{CHECK_END, Settings, replace};
use crate::backend::EntitySignal;
use crate::state::SessionState;
use crate::time;
use crate::worker::{EntityCall, EntityReply};

const END: &str = "expirationTimeUtc";
/// The end that the sender of a check knew.
const EXPECTED: &str = "expectedExpirationTimeUtc";

fn end_of(state: &SessionState) -> Option<DateTime<Utc>> {
    time::read(state.data().get(END)?.as_str()?)
}

fn set_end(state: &mut SessionState, end: Option<DateTime<Utc>>) -> Result<()> {
    if end.is_none() && !state.data().contains_key(END) {
        return Ok(());
    }
    state.change(|data| {
        match end {
            Some(end) => data.insert(END.to_owned(), time::write(end).into()),
            None => data.remove(END),
        };
        Ok(())
    })
}

impl Settings {
    /// Moves the end after a turn. A check that is on its way finds the later end itself, so only a first or an earlier end needs a
    /// new one.
    pub(super) fn move_end(
        &self,
        state: &mut SessionState,
        call: &EntityCall,
        now: DateTime<Utc>,
    ) -> Result<Option<EntitySignal>> {
        let old = end_of(state);
        // A time that no calendar has is no limit.
        let end = self
            .time_to_live
            .and_then(|time| now.checked_add_signed(chrono::TimeDelta::from_std(time).ok()?));
        set_end(state, end)?;
        let Some(end) = end.filter(|end| old.is_none_or(|old| *end < old)) else {
            return Ok(None);
        };
        Ok(Some(self.check_at(call, end, now)))
    }

    fn check_at(&self, call: &EntityCall, end: DateTime<Utc>, now: DateTime<Utc>) -> EntitySignal {
        let pause = chrono::TimeDelta::from_std(self.check_pause).unwrap_or_default();
        let first = now.checked_add_signed(pause).unwrap_or(end);
        let input = json!({EXPECTED: time::write(end)});
        EntitySignal::new(call.entity.clone(), CHECK_END, Some(input)).at(end.max(first).into())
    }

    /// Deletes the conversation when its time is over now. A turn can have moved the end since the signal went out.
    pub(super) async fn check_end(&self, call: &EntityCall) -> Result<EntityReply> {
        if call.state.is_none() {
            return Ok(EntityReply::default());
        }
        let mut state = self.open(call)?.state;
        let Some(end) = end_of(&state) else {
            return Ok(EntityReply::default());
        };
        if self.time_to_live.is_none() {
            set_end(&mut state, None)?;
            self.check_size(&state)?;
            return Ok(replace(state, None));
        }
        let now = self.now();
        if now >= end {
            return Ok(self.gone(call).await);
        }
        let expected = call.input.as_ref().and_then(|input| input.get(EXPECTED));
        let expected = expected.and_then(Value::as_str).and_then(time::read);
        let mut reply = EntityReply::default();
        // Another check, with an earlier time, is on its way when this one expected a later end.
        if expected.is_none_or(|expected| expected <= end) {
            reply.signals.push(self.check_at(call, end, now));
        }
        Ok(reply)
    }
}
