//! Removes the saved answers at the end of their time, also when no turn comes.
//!
//! The entity sends a signal to itself for the next end. The state has the time and the token of the one signal that counts, in the
//! format of .NET. Each other signal is an old one, or it is for a conversation that somebody deleted: it does nothing.

use std::time::Duration;

use agent_framework_core::types::{JsonMap, Result};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{Settings, replace};
use crate::backend::EntitySignal;
use crate::state::{SavedState, SessionState};
use crate::worker::{EntityCall, EntityReply};
use crate::{invalid, time};

/// The name of .NET, so that each program understands a signal of the other one.
pub(super) const CHECK: &str = "CheckAndExpireResults";
const KEY: &str = "Microsoft.Agents.AI.DurableTask.resultExpiry";
/// Many ends that are near to each other need only one check.
const PAUSE: Duration = Duration::from_mins(1);
const FIELDS: [&str; 4] = ["version", "entityId", "scheduledResultExpiryUtc", "token"];

/// The signal that counts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Check {
    at: DateTime<Utc>,
    token: String,
    entity: String,
}

impl Check {
    fn new(at: DateTime<Utc>, entity: String) -> Self {
        let token = uuid::Uuid::new_v4().simple().to_string();
        Self { at, token, entity }
    }

    fn read(input: &Value) -> Option<Self> {
        let text = |name: &str| input.get(name).and_then(Value::as_str);
        Some(Self {
            at: time::read(text("scheduledTime")?)?,
            token: text("token")?.to_owned(),
            entity: text("entityId")?.to_owned(),
        })
    }

    fn signal(&self, call: &EntityCall) -> EntitySignal {
        let input = json!({
            "scheduledTime": time::write(self.at), "token": self.token, "entityId": self.entity,
        });
        EntitySignal::new(call.entity.clone(), CHECK, Some(input)).at(self.at.into())
    }
}

/// What the state knows about the checks.
struct Schedule {
    pending: Option<Check>,
    /// Fields of a newer program.
    other: JsonMap,
}

impl Schedule {
    fn read(state: &SessionState, entity: &str) -> Result<Option<Self>> {
        let Some(saved) = state.extension(KEY) else {
            return Ok(None);
        };
        let schedule = saved.as_object().and_then(|saved| Self::of(saved, entity));
        schedule.map(Some).ok_or_else(|| {
            invalid(format!(
                "The '{KEY}' schedule metadata is malformed, unsupported, or belongs to another entity. The state was not changed."
            ))
        })
    }

    fn of(saved: &JsonMap, entity: &str) -> Option<Self> {
        let [version, own, at, token] = FIELDS.map(|name| saved.get(name));
        if version?.as_i64() != Some(1) || own?.as_str() != Some(entity) {
            return None;
        }
        let pending = match (at?, token?) {
            (Value::Null, Value::Null) => None,
            (Value::String(at), Value::String(token)) => {
                let at = DateTime::parse_from_rfc3339(at).ok()?;
                let id = uuid::Uuid::try_parse(token).ok()?;
                let is_token = token.len() == 32 && !id.is_nil();
                let is_utc = at.offset().local_minus_utc() == 0;
                let check = Check {
                    at: at.to_utc(),
                    token: token.clone(),
                    entity: entity.to_owned(),
                };
                Some((is_token && is_utc).then_some(check)?)
            }
            _ => return None,
        };
        let mut other = saved.clone();
        other.retain(|name, _| !FIELDS.contains(&name.as_str()));
        Some(Self { pending, other })
    }

    fn write(mut other: JsonMap, pending: Option<&Check>, entity: &str) -> Value {
        let values = [
            json!(1),
            json!(entity),
            json!(pending.map(|check| time::write(check.at))),
            json!(pending.map(|check| &check.token)),
        ];
        let names = FIELDS.map(str::to_owned);
        other.extend(names.into_iter().zip(values));
        other.into()
    }
}

/// A state with notes that this program cannot read must not get a new turn.
pub(super) fn check_notes(state: &SessionState, entity: &str) -> Result<()> {
    Schedule::read(state, entity).map(drop)
}

impl Settings {
    /// Plans the next check after a turn. A chain of checks that is there goes on, also when it is off for this agent.
    pub(super) fn plan_cleanup(
        &self,
        state: &mut SessionState,
        call: &EntityCall,
        now: DateTime<Utc>,
    ) -> Result<Option<EntitySignal>> {
        if self.cleans_results || state.extension(KEY).is_some() {
            plan(state, call, now, None)
        } else {
            Ok(None)
        }
    }

    /// Removes the answers whose time is over, and plans the next check. A call without an input repairs a chain that broke.
    pub(super) fn check_results(&self, call: &EntityCall) -> Result<EntityReply> {
        let nothing = EntityReply::default;
        let Some(state) = &call.state else {
            return Ok(nothing());
        };
        // An old state has no saved answers. It stays as it is, because only a turn may bring it to the new version.
        let SavedState::Current(old) = SavedState::from_text(state)? else {
            return Ok(nothing());
        };
        let schedule = Schedule::read(&old, &call.entity.to_string())?;
        let mut done = None;
        if let Some(input) = &call.input {
            let pending = schedule.and_then(|schedule| schedule.pending);
            let own = Check::read(input);
            if own.is_none() || own != pending {
                return Ok(nothing());
            }
            done = own.map(|check| check.at);
        }
        let mut state = old.clone();
        let now = self.now();
        let signal = plan(&mut state, call, now, done)?;
        if state == old {
            return Ok(nothing());
        }
        self.check_size(&state)?;
        state.check_follows(&old, now)?;
        let mut reply = replace(state, None);
        reply.signals.extend(signal);
        Ok(reply)
    }
}

/// `done` is the time of the check that runs now.
fn plan(
    state: &mut SessionState,
    call: &EntityCall,
    now: DateTime<Utc>,
    done: Option<DateTime<Utc>>,
) -> Result<Option<EntitySignal>> {
    let entity = call.entity.to_string();
    let schedule = Schedule::read(state, &entity)?;
    state.expire(now)?;
    let (old, other) = schedule.map_or_else(Default::default, |own| (own.pending, own.other));
    // A check whose time is over did not come. The new one gets another token, so the old one does nothing when it comes late.
    let waiting = (old.clone()).filter(|check| done.is_none() && check.at > now);
    let mut signal = None;
    let pending = match state.next_end(now)? {
        None => None,
        Some(end) => {
            // The clock of this worker can be behind the scheduler. Then the same check would come at once, again and again.
            let from = done.map_or(now, |done| done.max(now));
            let at = end.max(time::after(from, PAUSE).unwrap_or(end));
            Some(match waiting {
                Some(check) if check.at <= at => check,
                _ => {
                    let check = Check::new(at, entity.clone());
                    signal = Some(check.signal(call));
                    check
                }
            })
        }
    };
    if pending != old {
        state.set_extension(KEY, Schedule::write(other, pending.as_ref(), &entity))?;
    }
    Ok(signal)
}
