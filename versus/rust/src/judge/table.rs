//! The numbers of a comparison.

use std::collections::BTreeMap;
use std::fmt::{Display, Formatter, Result};

use super::Group;

/// How many scenarios of each area are the same.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    /// The areas with their numbers.
    pub areas: BTreeMap<String, Row>,
}

/// The numbers of one area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Row {
    /// All scenarios.
    pub scenarios: usize,
    /// The same as Python, after the rules for all scenarios.
    pub equal: usize,
    /// Different on purpose.
    pub wanted: usize,
    /// Different because of a mistake here.
    pub defect: usize,
    /// It needs a feature that does not exist yet.
    pub missing: usize,
}

impl Table {
    pub(super) fn count(&mut self, name: &str, group: Option<Group>) {
        let area = name.split('/').next().unwrap_or(name);
        let row = self.areas.entry(area.to_owned()).or_default();
        row.scenarios += 1;
        *match group {
            None => &mut row.equal,
            Some(Group::Wanted) => &mut row.wanted,
            Some(Group::Defect) => &mut row.defect,
            Some(Group::Missing) => &mut row.missing,
        } += 1;
    }

    /// The numbers of all areas together.
    #[must_use]
    pub fn total(&self) -> Row {
        self.areas.values().fold(Row::default(), |sum, row| Row {
            scenarios: sum.scenarios + row.scenarios,
            equal: sum.equal + row.equal,
            wanted: sum.wanted + row.wanted,
            defect: sum.defect + row.defect,
            missing: sum.missing + row.missing,
        })
    }
}

impl Display for Table {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> Result {
        writeln!(
            formatter,
            "| Area | Scenarios | Equal | Wanted difference | Our defect | Missing |"
        )?;
        writeln!(formatter, "| --- | ---: | ---: | ---: | ---: | ---: |")?;
        let total = self.total();
        let areas = self.areas.iter().map(|(area, row)| (area.as_str(), row));
        for (area, row) in areas.chain([("all", &total)]) {
            let Row {
                scenarios,
                equal,
                wanted,
                defect,
                missing,
            } = row;
            writeln!(
                formatter,
                "| {area} | {scenarios} | {equal} | {wanted} | {defect} | {missing} |"
            )?;
        }
        Ok(())
    }
}
