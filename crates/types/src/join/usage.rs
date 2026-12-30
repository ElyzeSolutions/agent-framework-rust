//! Adds token counts.

use std::collections::BTreeSet;
use std::ops::AddAssign;

use crate::UsageDetails;

/// A count that was not measured counts as 0. A name with a value that is not a count is left out of the sum.
impl AddAssign<&Self> for UsageDetails {
    fn add_assign(&mut self, later: &Self) {
        self.combine(later, |first, second| {
            Some(first.unwrap_or(0).saturating_add(second.unwrap_or(0)))
        });
    }
}

impl UsageDetails {
    /// Adds later counts and remembers which totals are not complete.
    ///
    /// The total counts a value that was not measured as 0. `unmeasured` keeps the names of these counts, so that a budget does not
    /// take a part for the whole.
    pub fn add_tracked(&mut self, later: &Self, unmeasured: &mut BTreeSet<String>) {
        for (name, count) in self.iter().chain(later.iter()) {
            if count.is_none() && !unmeasured.contains(name) {
                unmeasured.insert(name.to_owned());
            }
        }
        *self += later;
        unmeasured.retain(|name| self.contains(name));
    }

    /// Adds later counts. A total with a part that was not measured counts as not measured.
    pub(super) fn add_measured(&mut self, later: &Self) {
        self.combine(later, |first, second| Some(first?.saturating_add(second?)));
    }
}
