//! The counters of a run that waits. The next run goes on with them, so a pause does not give a run new calls or new time.

use agent_framework_core::{Clock, Session, keys};
use serde_json::Value;

use super::state::{Approvals, Pause, look};
use crate::budget::Budget;
use crate::run::Run;

/// The counters that wait: beside the batch that waits for the host, or under the key of their own.
pub(crate) fn saved_budget(session: Option<&Session>, clock: &dyn Clock) -> Budget {
    let of_pause = session.and_then(|session| {
        // A damaged record stops the run a moment later, with an error that says so.
        let saved = look(session, |record| record.pause.as_ref()?.budget.clone());
        saved.ok().flatten()
    });
    of_pause.map_or_else(
        || Budget::of_session(session, clock),
        |saved| Budget::from_saved(saved, clock),
    )
}

impl Run {
    /// At the end of a run. A batch that waits for the host keeps the counters. For other requests the counters stay only when
    /// somebody put them into the session.
    pub(crate) fn end_budget(&mut self) {
        let Some(session) = self.approval_session().cloned() else {
            return;
        };
        let waiting = look(&session, |record| {
            (record.pause.is_some(), !record.pending.is_empty())
        });
        let (has_pause, has_requests) = waiting.unwrap_or_default();
        if has_pause {
            let saved = self.budget.to_saved(&*self.setup.config.clock);
            let kept = session.update(keys::APPROVALS, |record: &mut Approvals| {
                let pause: Option<&mut Pause> = record.pause.as_mut();
                if let Some(pause) = pause {
                    pause.budget = Some(saved);
                }
            });
            if let Err(error) = kept {
                tracing::warn!(error = %self.setup.log_text(&error), "the counters of the run are not in the session");
            }
            session.remove(keys::BUDGET);
        } else if !has_requests {
            session.remove(keys::BUDGET);
        } else if session.contains(keys::BUDGET) {
            self.keep_budget(&session);
        }
    }

    /// Puts the counters into the session, in a form that another process can read.
    pub(super) fn keep_budget(&self, session: &Session) {
        let saved = self.budget.to_saved(&*self.setup.config.clock);
        session.set(keys::BUDGET, Value::Object(saved));
    }

    /// The answer of the provider does not count, so its run did not happen.
    pub(crate) fn forget_budget(&mut self) {
        self.budget = Budget::new(&*self.setup.config.clock);
        if let Some(session) = self.approval_session() {
            session.remove(keys::BUDGET);
        }
    }
}
