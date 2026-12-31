//! The way of a conversation from an older version into this one.
//!
//! An older state does not say how a turn ended, nor which messages the agent took. Nobody can read that out of the conversation: an
//! answer there can be a part of one, and compaction removes entries. So the old deployment has to give the proof, or its owner
//! accepts that a late retry of an old request runs again.

mod inputs;
mod turns;

use std::collections::BTreeMap;
use std::time::Duration;

use agent_framework_core::types::{JsonMap, Result};
use chrono::{DateTime, Datelike as _, TimeDelta, Utc};
use serde_json::{Value, json};

use super::canonical::snapshot_digest;
use super::check::check_state;
use super::json::object;
use super::transcript::{INGESTION, INGESTION_PROFILE};
use super::{CONTRACT, SCHEMA, SessionState};
use crate::invalid;
use crate::retention::StateCapacityError;
use inputs::Inputs;
use turns::Turns;

const OLD_VERSIONS: [&str; 3] = ["1.0.0", "1.1.0", "1.2.0"];

const COMPLETION_REQUIRED: &str = "Legacy completion outcomes require authoritative completion evidence. Retained responses may be partial, and an accepted-message delivery journal does not establish invocation outcomes or recover lost completions. Supply a complete completion journal from the quiesced legacy deployment, including original results and authoritative completion timestamps for pruned responses. Otherwise keep the session on the old engine or explicitly start a new session generation.";

const JOURNAL_REQUIRED: &str = "Legacy ingestedPositions require recorded delivery evidence: a complete authoritative accepted-message journal from the quiesced legacy deployment, including evicted messages. If that journal is unavailable, keep the old session on the old engine rather than guessing delivery receipts.";

/// What is known about the turns of the old conversation.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum OldTurns {
    /// Nothing. Only a state without a conversation can move.
    #[default]
    Unknown,
    /// The list of all finished turns from the old deployment, also of the ones that are no longer in the conversation. Exactly
    /// `sourceDigest`, `evidenceId`, `complete: true` and `results`: the results in the shared form, with their original
    /// `completedAt` and without `resultExpiresAt`.
    Proven(Value),
    /// The conversation moves without a proof. A late retry of an old request runs again, as it did in the old program.
    Cutover,
}

/// Turns a state of version 1 into the version of this program. It reads and writes nothing itself.
///
/// The old deployment must have stopped before. The value cannot check that, and it cannot check that a proof is complete: both are
/// the word of the operator.
#[derive(Clone)]
#[must_use]
pub struct Migration {
    session: String,
    id: String,
    transfer: String,
    window: Duration,
    max_bytes: Option<u64>,
    inputs: Option<Value>,
    turns: OldTurns,
}

impl Migration {
    /// A migration with a name, `id`, and with the name of the decision that gave the conversation to the new owner, `transfer`.
    /// `session` is the id of the session in the old program, because a service can know the conversation by it.
    pub fn new(
        session: impl Into<String>,
        id: impl Into<String>,
        transfer: impl Into<String>,
    ) -> Self {
        Self {
            session: session.into(),
            id: id.into(),
            transfer: transfer.into(),
            window: Duration::from_mins(1),
            max_bytes: None,
            inputs: None,
            turns: OldTurns::Unknown,
        }
    }

    /// Sets how long the old answers can be read after the migration. Default: 60 seconds.
    pub fn with_delivery_window(mut self, window: Duration) -> Self {
        self.window = window;
        self
    }

    /// Refuses a new state above this size.
    pub fn with_max_bytes(mut self, bytes: u64) -> Self {
        self.max_bytes = Some(bytes);
        self
    }

    /// Gives the list of all messages that the old agent took: `sourceDigest`, `evidenceId`, `complete: true`, `messages` and, when
    /// the old state counts positions, `messagePositions` with one entry for each message.
    pub fn with_inputs(mut self, evidence: Value) -> Self {
        self.inputs = Some(evidence);
        self
    }

    /// Says what is known about the old turns.
    pub fn with_turns(mut self, turns: OldTurns) -> Self {
        self.turns = turns;
        self
    }

    /// The new state. `digest` is the [`snapshot_digest`] of `source` as the operator got it, so that nobody migrates another state.
    ///
    /// # Errors
    ///
    /// The source is no valid state of version 1, a proof is missing or does not fit, or the new state is too large. The error names
    /// no value of the state.
    pub fn apply(
        &self,
        source: &JsonMap,
        digest: &str,
        now: DateTime<Utc>,
    ) -> Result<SessionState> {
        self.check()?;
        if !super::is_digest(&digest.into()) {
            return Err(invalid(
                "source_digest must be a lowercase SHA-256 snapshot digest.",
            ));
        }
        if snapshot_digest(source) != digest {
            return Err(invalid(
                "source_digest does not match the canonical source snapshot.",
            ));
        }
        let mut data = old_data(source)?;
        let expires = self.end_of_answers(now)?;
        if data.contains_key("migration") {
            return Err(invalid(
                "Legacy state already contains reserved migration metadata; refusing to overwrite it.",
            ));
        }
        let positions = inputs::positions(&data)?;
        self.check_proofs(&data, !positions.is_empty())?;
        let turns = match &self.turns {
            OldTurns::Proven(evidence) => Turns::read(evidence, digest, &expires)?,
            _ => Turns::default(),
        };
        let mut target = source.clone();
        data.insert("terminalResults".to_owned(), turns.results.clone().into());
        data.insert(
            "completionReceipts".to_owned(),
            turns.receipts.clone().into(),
        );
        target.insert("schemaVersion".to_owned(), SCHEMA.into());
        if target.contains_key("dafxSchema") {
            let mark = json!({"contract": CONTRACT, "version": SCHEMA});
            target.insert("dafxSchema".to_owned(), mark);
        }
        target.insert("data".to_owned(), data.into());
        // The checks below read the entries, so the entries must be valid first.
        let mut state = SessionState::from_json(target)?;
        if !matches!(self.turns, OldTurns::Cutover) {
            turns.check_conversation(state.history())?;
        }
        let session = self.session(state.data())?;
        let inputs = self.read_inputs(digest, &positions, &state)?;
        let mut mark = json!({
            "id": self.id,
            "sourceDigest": digest,
            "sourceSessionId": self.session,
            "ownershipTransferId": self.transfer,
            "createdAt": crate::time::write(now),
        });
        if let Some(mark) = mark.as_object_mut() {
            let mut add = |name: &str, id: Option<&str>| {
                if let Some(id) = id {
                    mark.insert(name.to_owned(), id.into());
                }
            };
            add("evidenceId", inputs.evidence.as_deref());
            add("completionEvidenceId", turns.evidence.as_deref());
        }
        state.change(|data| {
            data.insert("session".to_owned(), session.into());
            data.insert("migration".to_owned(), mark);
            if !inputs.known.is_empty() {
                let notes = json!({
                    "profile": INGESTION_PROFILE, "version": 1, "messages": inputs.known,
                });
                data.insert(INGESTION.to_owned(), notes);
            }
            Ok(())
        })?;
        self.check_size(&state)?;
        Ok(state)
    }

    fn check(&self) -> Result<()> {
        for (name, value) in [
            ("source_session_id", &self.session),
            ("migration_id", &self.id),
            ("ownership_transfer_id", &self.transfer),
        ] {
            if value.trim().is_empty() {
                return Err(invalid(format!("{name} must be a nonblank string.")));
            }
        }
        if self.window.as_secs() == 0 {
            return Err(invalid(
                "delivery_window_seconds must be a positive integer.",
            ));
        }
        if self.max_bytes == Some(0) {
            return Err(invalid("max_state_bytes must be a positive integer."));
        }
        Ok(())
    }

    fn end_of_answers(&self, now: DateTime<Utc>) -> Result<String> {
        let end = TimeDelta::from_std(self.window).ok();
        let end = end.and_then(|window| now.checked_add_signed(window));
        // The other languages have no year after 9999.
        let end = end.filter(|end| end.year() <= 9999);
        end.map(crate::time::write).ok_or_else(|| {
            invalid("delivery_window_seconds exceeds the representable bounded grace period.")
        })
    }

    fn check_proofs(&self, data: &JsonMap, has_positions: bool) -> Result<()> {
        let is_cut = data.contains_key("truncation");
        if matches!(self.turns, OldTurns::Cutover) && (is_cut || has_positions) {
            return Err(invalid(
                "Completion cutover does not establish missing truncated history or ingestion cursor provenance.",
            ));
        }
        if has_positions && self.inputs.is_none() {
            return Err(invalid(JOURNAL_REQUIRED));
        }
        let has = |name: &str| match data.get(name) {
            Some(Value::Array(items)) => !items.is_empty(),
            Some(Value::Object(map)) => !map.is_empty(),
            _ => false,
        };
        let is_used = is_cut || has_positions || has("conversationHistory") || has("session");
        if is_used && matches!(self.turns, OldTurns::Unknown) {
            return Err(invalid(COMPLETION_REQUIRED));
        }
        Ok(())
    }

    fn read_inputs(
        &self,
        digest: &str,
        positions: &BTreeMap<String, i64>,
        state: &SessionState,
    ) -> Result<Inputs> {
        let ids: Vec<&str> = inputs::request_ids(state.history()).collect();
        let Some(evidence) = &self.inputs else {
            return Ok(Inputs::of_ids(&ids));
        };
        let inputs = Inputs::read(evidence, digest, positions)?;
        if !inputs.known.is_empty() && matches!(self.turns, OldTurns::Unknown) {
            return Err(invalid(COMPLETION_REQUIRED));
        }
        if ids.iter().all(|id| inputs.known.contains_key(*id)) {
            return Ok(inputs);
        }
        Err(invalid(
            "Recorded delivery evidence must include every retained legacy request message ID.",
        ))
    }

    /// The saved session under its old id.
    fn session(&self, data: &JsonMap) -> Result<JsonMap> {
        let mut session = match data.get("session") {
            None => JsonMap::new(),
            Some(session) => object(session, "Legacy session")?.clone(),
        };
        match session.get("session_id") {
            None | Some(Value::Null) => {}
            Some(Value::String(id)) if id.trim().is_empty() || *id == self.session => {}
            Some(Value::String(_)) => {
                return Err(invalid(
                    "Legacy session.session_id must match source_session_id to preserve external-store identity.",
                ));
            }
            Some(_) => {
                return Err(invalid(
                    "Legacy session.session_id must be a string or null.",
                ));
            }
        }
        if session.get("state").is_some_and(|state| !state.is_object()) {
            return Err(invalid(
                "Legacy session.state must be an object when present.",
            ));
        }
        if !matches!(
            session.get("service_session_id"),
            None | Some(Value::Null | Value::String(_) | Value::Object(_))
        ) {
            return Err(invalid(
                "Legacy session.service_session_id must be a string, object or null.",
            ));
        }
        session.insert("session_id".to_owned(), self.session.as_str().into());
        session.entry("state").or_insert_with(|| json!({}));
        Ok(session)
    }

    fn check_size(&self, state: &SessionState) -> Result<()> {
        self.max_bytes
            .map_or(Ok(()), |budget| StateCapacityError::check(state, budget))
    }
}

/// The data of a valid state of version 1, with a conversation.
fn old_data(source: &JsonMap) -> Result<JsonMap> {
    let version = source.get("schemaVersion").and_then(Value::as_str);
    if !version.is_some_and(|version| OLD_VERSIONS.contains(&version)) {
        return Err(invalid(
            "Explicit migration accepts only legacy shared 1.0.0, 1.1.0 or 1.2.0, never a v2 source.",
        ));
    }
    let data = source.get("data").unwrap_or(&Value::Null);
    let data = object(data, "Legacy state data")?;
    if data.contains_key(INGESTION) {
        return Err(invalid(
            "Legacy data contains reserved pythonIngestion metadata; explicit migration does not accept it.",
        ));
    }
    check_state(source)?;
    let mut data = data.clone();
    data.entry("conversationHistory")
        .or_insert_with(|| json!([]));
    Ok(data)
}
