//! Hides the oldest groups.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::transcript::{GroupKind, Tokenizer};
use agent_framework_core::types::Result;

use super::{Pins, SharedTokenizer, group_strategy, require};
use crate::groups::Groups;
use crate::reason;

/// Hides the oldest groups when the list is too long.
///
/// It counts messages, or tokens with [`with_tokenizer`](Self::with_tokenizer). Instructions and the newest group always stay, so
/// the result can still be too long.
#[derive(Clone)]
pub struct TruncationStrategy {
    limit: u64,
    target: u64,
    keeps_system: bool,
    keeps_first_question: bool,
    by_turn: bool,
    pub(super) pins: Pins,
    pub(super) tokenizer: Option<SharedTokenizer>,
}

group_strategy!(TruncationStrategy);

impl TruncationStrategy {
    /// Starts above `limit` and hides groups until `target` is reached.
    ///
    /// # Errors
    ///
    /// A number is 0, or the target is above the limit.
    pub fn new(limit: u64, target: u64) -> Result<Self> {
        let mut strategy = Self {
            limit: 0,
            target: 0,
            keeps_system: true,
            keeps_first_question: false,
            by_turn: false,
            pins: Pins::default(),
            tokenizer: None,
        };
        strategy.set_limits(limit, target)?;
        Ok(strategy)
    }

    pub(super) fn set_limits(&mut self, limit: u64, target: u64) -> Result<()> {
        require(limit > 0, "max_n must be greater than 0.")?;
        require(target > 0, "compact_to must be greater than 0.")?;
        require(
            target <= limit,
            "compact_to must be less than or equal to max_n.",
        )?;
        self.limit = limit;
        self.target = target;
        Ok(())
    }

    /// Counts tokens in place of messages.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Arc<dyn Tokenizer>) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    /// Chooses whether instructions always stay. The default is yes.
    #[must_use]
    pub fn preserve_system(mut self, keeps: bool) -> Self {
        self.keeps_system = keeps;
        self
    }

    /// Chooses whether the first message of a person always stays. The default is no.
    #[must_use]
    pub fn preserve_first_user_group(mut self, keeps: bool) -> Self {
        self.keeps_first_question = keeps;
        self
    }

    /// Hides whole turns. A turn with a protected group, or one that waits for a result or a person, stays as a whole.
    #[must_use]
    pub fn by_turn(mut self) -> Self {
        self.by_turn = true;
        self
    }

    pub(super) fn decide(&self, groups: &mut Groups<'_>) {
        let size = |groups: &Groups<'_>| {
            if self.tokenizer.is_some() {
                groups.visible_tokens()
            } else {
                u64::try_from(groups.visible_messages()).unwrap_or(u64::MAX)
            }
        };
        if size(groups) <= self.limit {
            return;
        }
        for unit in self.units(groups) {
            if size(groups) <= self.target {
                return;
            }
            for index in unit {
                groups.exclude(index, reason::TRUNCATION);
            }
        }
    }

    /// What can go, the oldest first. All groups of one unit go together.
    fn units(&self, groups: &Groups<'_>) -> Vec<Vec<usize>> {
        let first_question = groups.iter().find(|group| group.kind() == GroupKind::User);
        let first_question = first_question
            .filter(|_| self.keeps_first_question)
            .map(|group| group.index());
        let kept = [first_question, groups.last_needed()];
        let is_system = |index| {
            groups
                .get(index)
                .is_some_and(|group| group.kind() == GroupKind::System)
        };
        let mut free = Vec::new();
        let mut kept_turns = HashSet::new();
        for group in groups.visible() {
            if self.keeps_system && is_system(group.index()) {
                continue;
            }
            let is_kept = kept.contains(&Some(group.index())) || self.pins.hold(&group);
            if is_kept || (self.by_turn && group.has_open_call()) {
                kept_turns.insert(group.turn());
            }
            if !is_kept {
                free.push((group.index(), group.turn()));
            }
        }
        if !self.by_turn {
            return free.into_iter().map(|(index, _)| vec![index]).collect();
        }
        let mut units: Vec<Vec<usize>> = Vec::new();
        let mut by_turn = HashMap::new();
        for (index, turn) in free
            .into_iter()
            .filter(|(_, turn)| !kept_turns.contains(turn))
        {
            let unit = *by_turn.entry(turn).or_insert_with(|| {
                units.push(Vec::new());
                units.len() - 1
            });
            if let Some(unit) = units.get_mut(unit) {
                unit.push(index);
            }
        }
        units
    }
}
