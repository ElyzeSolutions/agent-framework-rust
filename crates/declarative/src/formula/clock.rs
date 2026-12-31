//! Where a formula gets the time from.

use std::fmt;
use std::sync::{Arc, LazyLock};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Clock, SystemClock};
use jiff::civil::DateTime;
use jiff::tz::{AmbiguousOffset, Offset, TimeZone};
use jiff::{SignedDuration, Timestamp};

/// The time for `Now()`, `Today()` and `IsToday()`, and the time zone of all dates of a formula.
///
/// The default is the clock and the time zone of the machine. A server often has the zone UTC, so a program for people in one place sets
/// their zone.
///
/// ```
/// use agent_framework_declarative::{Formula, FormulaClock, FormulaRandom, Record};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let clock = FormulaClock::default().time_zone("Europe/Zurich")?;
/// let formula = Formula::parse(r#"DateTimeValue("2024-07-01T10:00:00Z")"#)?;
/// let value = formula.evaluate_with(&Record::new(), &clock, &FormulaRandom::default())?;
/// assert_eq!(value.as_text(), Some("2024-07-01T12:00:00"));
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct FormulaClock {
    clock: Arc<dyn Clock>,
    zone: TimeZone,
}

impl FormulaClock {
    /// Another clock, for example the one of a test. The time zone is the one of the machine.
    #[must_use]
    pub fn new(clock: impl Clock + 'static) -> Self {
        Self {
            clock: Arc::new(clock),
            zone: TimeZone::system(),
        }
    }

    /// Sets the time zone with its name in the database of IANA, for example `Europe/Zurich`.
    ///
    /// # Errors
    ///
    /// The zone does not exist.
    pub fn time_zone(mut self, name: &str) -> Result<Self> {
        self.zone = TimeZone::get(name).map_err(|error| {
            let text = format!("The time zone '{name}' is not known");
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        Ok(self)
    }

    /// For a formula that runs without a workflow.
    pub(crate) fn system() -> &'static Self {
        static SYSTEM: LazyLock<FormulaClock> = LazyLock::new(FormulaClock::default);
        &SYSTEM
    }

    /// The time on the wall now. None: the clock is outside of the calendar.
    pub(super) fn now(&self) -> Option<DateTime> {
        let now = Timestamp::try_from(self.clock.wall()).ok()?;
        Some(self.wall(now))
    }

    pub(super) fn wall(&self, at: Timestamp) -> DateTime {
        self.zone.to_datetime(at)
    }

    /// An hour that is there two times in autumn counts as winter time, as in .NET.
    pub(super) fn offset(&self, at: DateTime) -> Offset {
        match self.zone.to_ambiguous_timestamp(at).offset() {
            AmbiguousOffset::Unambiguous { offset } => offset,
            AmbiguousOffset::Gap { before, .. } => before,
            AmbiguousOffset::Fold { after, .. } => after,
        }
    }

    pub(super) fn timestamp(&self, at: DateTime) -> Option<Timestamp> {
        self.offset(at).to_timestamp(at).ok()
    }

    /// The end of the hour that is not there in spring, for a time inside of it. Each other time stays.
    pub(super) fn valid(&self, at: DateTime) -> DateTime {
        let AmbiguousOffset::Gap { before, .. } = self.zone.to_ambiguous_timestamp(at).offset()
        else {
            return at;
        };
        let after = before.to_timestamp(at).ok();
        // One step more, because the first moment of the hour is the change itself.
        let after = after.and_then(|at| at.checked_add(SignedDuration::from_millis(1)).ok());
        let change = after.and_then(|after| self.zone.preceding(after).next());
        change.map_or(at, |change| self.wall(change.timestamp()))
    }
}

impl Default for FormulaClock {
    fn default() -> Self {
        Self::new(SystemClock)
    }
}

impl fmt::Debug for FormulaClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FormulaClock")
            .field("time_zone", &self.zone.iana_name())
            .finish_non_exhaustive()
    }
}
