//! Conversations of an older version: the upgrade at their own address, and the way into a new entity.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::{Settings, replace, session};
use crate::invalid;
use crate::names::AddressVersion;
use crate::state::{Migration, OldTurns, SavedState, SessionState, snapshot_digest};
use crate::worker::{EntityCall, EntityReply};

const REQUIRED: [&str; 6] = [
    "source",
    "sourceDigest",
    "sourceSessionId",
    "destinationSessionId",
    "migrationId",
    "ownershipTransferId",
];
const OPTIONAL: [&str; 3] = [
    "deliveryEvidence",
    "completionEvidence",
    "requireKnownOutcomes",
];

/// What the old deployment knows about one of its conversations. Without a value the conversation goes on with no proof: a late retry
/// of an old request runs again.
#[derive(Clone, Default)]
pub struct OldProof {
    /// All messages that the agent took, see [`Migration::with_inputs`].
    pub inputs: Option<Value>,
    /// All turns that finished, see [`OldTurns::Proven`].
    pub turns: Option<Value>,
}

/// Finds the proof for a state of the entity with this address. It can run more than once for the same state.
pub type FindProof = dyn Fn(&JsonMap, &str) -> Result<OldProof> + Send + Sync;

/// The conversations of the generation before this one.
#[derive(Clone, Default)]
pub(super) struct OldSessions(pub Option<Arc<FindProof>>);

impl OldSessions {
    pub(super) fn is_like(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(one), Some(two)) => Arc::ptr_eq(one, two),
            (one, two) => one.is_none() && two.is_none(),
        }
    }
}

impl fmt::Debug for OldSessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OldSessions")
            .field("has_proof", &self.0.is_some())
            .finish()
    }
}

/// The saved state of an entity for a write.
pub(super) struct Opened {
    pub state: SessionState,
    /// The saved one has an older version. A write puts the new one in its place.
    pub is_upgraded: bool,
}

impl Settings {
    /// The saved state. An entity without a state has a new one.
    pub(super) fn open(&self, call: &EntityCall) -> Result<Opened> {
        let saved = match call.state.as_deref() {
            None | Some("null") => SavedState::Current(SessionState::new()),
            Some(text) => SavedState::from_text(text)?,
        };
        let is_upgraded = matches!(saved, SavedState::Legacy(_));
        let mut state = match (saved, &self.old_sessions) {
            (SavedState::Legacy(old), Some(sessions)) => {
                self.upgrade(old.json(), sessions, &call.entity.to_string())?
            }
            (saved, _) => saved.writable()?,
        };
        self.stamp(&mut state);
        Ok(Opened { state, is_upgraded })
    }

    /// Notes the version of the rules. The first generation of addresses has no place for it.
    pub(super) fn stamp(&self, state: &mut SessionState) {
        if self.version != AddressVersion::V1 {
            state.stamp();
        }
    }

    /// The conversation stays at its address and keeps its session. The next write saves the new version.
    fn upgrade(&self, old: &JsonMap, sessions: &OldSessions, own: &str) -> Result<SessionState> {
        let proof = match &sessions.0 {
            Some(find) => find(old, own)?,
            None => OldProof::default(),
        };
        let digest = snapshot_digest(old);
        let turns = proof.turns.map_or(OldTurns::Cutover, OldTurns::Proven);
        let mut migration = Migration::new(own, digest.as_str(), "in-place")
            .with_delivery_window(self.window)
            .with_turns(turns);
        if let Some(inputs) = proof.inputs {
            migration = migration.with_inputs(inputs);
        }
        let mut state = migration.apply(old, &digest, self.now())?;
        // These notes are for a state that went to another address.
        state.change(|data| {
            data.remove("migration");
            Ok(())
        })?;
        state.stamp();
        self.check_size(&state)?;
        Ok(state)
    }

    /// Takes the exported state of an old entity into this new one. The old deployment must have stopped. The same request again
    /// changes nothing.
    pub(super) fn migrate(&self, call: &EntityCall) -> Result<EntityReply> {
        let own = call.entity.to_string();
        let old = self.open(call)?.state;
        session::source_id(&old, &own)?;
        let input = call.input.as_ref().and_then(Value::as_object);
        let request = Request::read(input, &own)?;
        let result = json!({"status": "migrated", "migrationId": request.id, "sessionId": own});
        if request.is_done(&old)? {
            return Ok(EntityReply {
                result: Some(result),
                ..EntityReply::default()
            });
        }
        if !old.is_unused() {
            return Err(invalid(
                "Migration destination must be empty; an existing or different migration cannot be replaced.",
            ));
        }
        let turns = request.turns.cloned();
        let turns = turns.map_or(OldTurns::Unknown, OldTurns::Proven);
        let mut migration = Migration::new(request.session, request.id, request.transfer)
            .with_delivery_window(self.window)
            .with_turns(turns);
        if let Some(inputs) = request.inputs {
            migration = migration.with_inputs(inputs.clone());
        }
        let mut state = migration.apply(request.source, request.digest, self.now())?;
        state.change(|data| {
            let mark = data.get_mut("migration").and_then(Value::as_object_mut);
            if let Some(mark) = mark {
                mark.insert("requestDigest".to_owned(), request.own_digest.into());
                mark.insert("destinationSessionId".to_owned(), own.into());
            }
            Ok(())
        })?;
        // The source can have the number of its own address.
        state.set_generation(old.generation()?)?;
        self.stamp(&mut state);
        self.check_size(&state)?;
        Ok(replace(state, Some(result)))
    }
}

/// The order to take a state.
struct Request<'a> {
    source: &'a JsonMap,
    digest: &'a str,
    session: &'a str,
    id: &'a str,
    transfer: &'a str,
    inputs: Option<&'a Value>,
    turns: Option<&'a Value>,
    own_digest: String,
}

impl<'a> Request<'a> {
    fn read(input: Option<&'a JsonMap>, own: &str) -> Result<Self> {
        let is_complete = |input: &&JsonMap| {
            let is_known = |name: &str| REQUIRED.contains(&name) || OPTIONAL.contains(&name);
            REQUIRED.iter().all(|name| input.contains_key(*name))
                && input.keys().all(|name| is_known(name))
        };
        let input = input.filter(is_complete).ok_or_else(|| {
            invalid("Migration requires a complete explicit source and destination request.")
        })?;
        let text = |name: &str| {
            let text = input.get(name).and_then(Value::as_str);
            text.filter(|text| !text.trim().is_empty())
                .ok_or_else(|| invalid(format!("Migration {name} must be a nonblank string.")))
        };
        let session = text("sourceSessionId")?;
        let destination = text("destinationSessionId")?;
        let request = Self {
            digest: text("sourceDigest")?,
            session,
            id: text("migrationId")?,
            transfer: text("ownershipTransferId")?,
            source: input
                .get("source")
                .and_then(Value::as_object)
                .ok_or_else(|| invalid("Migration source must be an exported state object."))?,
            inputs: input
                .get("deliveryEvidence")
                .filter(|value| !value.is_null()),
            turns: input
                .get("completionEvidence")
                .filter(|value| !value.is_null()),
            own_digest: snapshot_digest(input),
        };
        if destination != own {
            return Err(invalid(
                "Migration destinationSessionId does not match this entity.",
            ));
        }
        if session == own {
            return Err(invalid(
                "Migration requires a separately addressed destination, never an in-place rewrite.",
            ));
        }
        // A caller cannot give up the proof, so the value only has to be one.
        if input
            .get("requireKnownOutcomes")
            .is_some_and(|value| !value.is_boolean())
        {
            return Err(invalid("require_known_outcomes must be a boolean."));
        }
        Ok(request)
    }

    /// Whether this same request went into the state before.
    fn is_done(&self, state: &SessionState) -> Result<bool> {
        let mark = state.data().get("migration").and_then(Value::as_object);
        let Some(mark) = mark else {
            return Ok(false);
        };
        if mark
            .get("requestDigest")
            .is_none_or(|digest| *digest != self.own_digest)
        {
            return Ok(false);
        }
        let id_of = |evidence: Option<&Value>| evidence?.get("evidenceId").cloned();
        let expected = [
            ("id", Some(self.id.into())),
            ("sourceDigest", Some(self.digest.into())),
            ("sourceSessionId", Some(self.session.into())),
            ("ownershipTransferId", Some(self.transfer.into())),
            ("evidenceId", id_of(self.inputs)),
            ("completionEvidenceId", id_of(self.turns)),
        ];
        let is_same = |(name, value): &(&str, Option<Value>)| mark.get(*name) == value.as_ref();
        if expected.iter().all(is_same) {
            return Ok(true);
        }
        Err(invalid(
            "Committed migration binding does not match the retry request",
        ))
    }
}
