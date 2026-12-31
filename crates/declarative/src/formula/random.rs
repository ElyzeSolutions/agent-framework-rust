//! Where a formula gets its random numbers from.

use std::fmt;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use agent_framework_core::types::JsonMap;
use sha2::{Digest as _, Sha256};

/// The numbers for `Rand()`, `RandBetween()`, `Shuffle()` and `GUID()`.
///
/// The default starts at another place each time. With [`Self::seeded`], the same formulas choose the same values again, for example in a
/// test. The numbers are good enough to choose and to name things. They are no source for a password or a key.
///
/// A workflow saves the place with its state. After a restart, a step that runs again chooses the same values as before.
///
/// ```
/// use agent_framework_declarative::{Formula, FormulaClock, FormulaRandom, Record};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let formula = Formula::parse("RandBetween(1, 1000000)")?;
/// let choose = |random: &FormulaRandom| {
///     formula.evaluate_with(&Record::new(), &FormulaClock::default(), random)
/// };
/// let random = FormulaRandom::seeded(7);
/// let first = choose(&random)?;
/// assert_ne!(choose(&random)?, first);
/// assert_eq!(choose(&FormulaRandom::seeded(7))?, first);
/// # Ok(())
/// # }
/// ```
#[derive(Default)]
pub struct FormulaRandom {
    /// Empty until the first number, so that a formula without one does not ask the operating system.
    seed: OnceLock<u128>,
    /// How many numbers are used.
    used: AtomicU64,
}

impl FormulaRandom {
    /// Numbers that are the same for the same seed.
    #[must_use]
    pub fn seeded(seed: u64) -> Self {
        Self {
            seed: OnceLock::from(u128::from(seed)),
            used: AtomicU64::new(0),
        }
    }

    fn seed(&self) -> u128 {
        *self.seed.get_or_init(|| uuid::Uuid::new_v4().as_u128())
    }

    /// The next number. It depends only on the seed and on how many came before, so a saved state needs nothing else.
    pub(super) fn next(&self) -> u128 {
        let used = self.used.fetch_add(1, Ordering::Relaxed);
        let hash = Sha256::new()
            .chain_update(self.seed().to_be_bytes())
            .chain_update(used.to_be_bytes())
            .finalize();
        let bytes = hash.iter().take(16);
        bytes.fold(0, |number, byte| (number << 8) | u128::from(*byte))
    }

    /// A number from zero to this one, without it. Zero gives zero.
    pub(super) fn below(&self, end: u128) -> u128 {
        self.next().checked_rem(end).unwrap_or_default()
    }

    /// A number from zero to one, without the one.
    pub(super) fn fraction(&self) -> f64 {
        // 52 random digits behind the exponent of 1.0 give each number from 1 to 2 with the same chance.
        let digits = u64::try_from(self.next() >> 76).unwrap_or_default();
        f64::from_bits(1.0_f64.to_bits() | digits) - 1.0
    }

    /// The place for a checkpoint.
    pub(crate) fn to_json(&self) -> JsonMap {
        let seed = format!("{:032x}", self.seed());
        let used = self.used.load(Ordering::Relaxed);
        JsonMap::from_iter([
            ("seed".to_owned(), seed.into()),
            ("used".to_owned(), used.into()),
        ])
    }

    /// Reads the form of [`Self::to_json`].
    pub(crate) fn from_json(saved: &serde_json::Value) -> Option<Self> {
        let seed = u128::from_str_radix(saved.get("seed")?.as_str()?, 16).ok()?;
        Some(Self {
            seed: OnceLock::from(seed),
            used: AtomicU64::new(saved.get("used")?.as_u64()?),
        })
    }
}

/// The clone goes on from the same place: both give the same numbers from here on.
impl Clone for FormulaRandom {
    fn clone(&self) -> Self {
        Self {
            seed: self.seed.clone(),
            used: AtomicU64::new(self.used.load(Ordering::Relaxed)),
        }
    }
}

/// Without the seed: who knows it, knows all numbers.
impl fmt::Debug for FormulaRandom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FormulaRandom")
            .field("used", &self.used)
            .finish_non_exhaustive()
    }
}
