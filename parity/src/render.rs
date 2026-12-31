//! Writes the report for people.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::report::{Counts, Report, Section, THIS_RUN};

type Column = (&'static str, fn(&Counts) -> Option<usize>);

/// Most reports have no such test, so an empty column is hidden.
const BY_HAND: Column = ("by hand", |counts| {
    (counts.by_hand > 0).then_some(counts.by_hand)
});

const PYTHON: &[Column] = &[
    ("total", |counts| Some(counts.total)),
    ("out of scope", |counts| Some(counts.out_of_scope)),
    ("excluded", |counts| Some(counts.excluded)),
    ("written", |counts| Some(counts.written)),
    BY_HAND,
    ("conditional", |counts| Some(counts.conditional)),
    ("open", |counts| Some(counts.open)),
    ("passed", |counts| counts.passed),
    ("failed", |counts| counts.failed),
    ("did not run", |counts| counts.did_not_run),
];

const DOTNET: &[Column] = &[
    ("total", |counts| Some(counts.total)),
    ("same as Python", |counts| Some(counts.same)),
    ("does not apply", |counts| Some(counts.excluded)),
    ("written", |counts| Some(counts.written)),
    BY_HAND,
    ("conditional", |counts| Some(counts.conditional)),
    ("open", |counts| Some(counts.open)),
    ("no answer", |counts| Some(counts.unanswered)),
    ("passed", |counts| counts.passed),
    ("failed", |counts| counts.failed),
    ("did not run", |counts| counts.did_not_run),
];

/// The first row has the names of the columns.
type Rows = Vec<Vec<String>>;

/// Each language with the columns that have a number in its totals.
fn sections(report: &Report) -> [(&'static str, &Section, Vec<Column>); 2] {
    let known = |section: &Section, columns: &[Column]| {
        let known = columns
            .iter()
            .filter(|(_, count)| count(&section.counts).is_some());
        known.copied().collect()
    };
    [
        ("Python", &report.python, known(&report.python, PYTHON)),
        (".NET", &report.dotnet, known(&report.dotnet, DOTNET)),
    ]
}

/// Says when the ignored tests ran, so nobody takes them for a part of each check.
fn by_hand(report: &Report) -> String {
    let mut dates: BTreeMap<&str, usize> = BTreeMap::new();
    let files = report.packages().flat_map(|package| &package.files);
    for date in files.flat_map(|file| file.by_hand.values()) {
        *dates.entry(date).or_default() += 1;
    }
    let mut text = String::new();
    for (date, count) in dates {
        let source = if date == THIS_RUN {
            "these results".to_owned()
        } else {
            format!("saved results, {date}")
        };
        let (tests, they) = match count {
            1 => ("test", "It is"),
            _ => ("tests", "They are"),
        };
        let _ = writeln!(
            text,
            "By hand: {count} ignored {tests} ran with {source}. {they} not a part of each check."
        );
    }
    text
}

/// A table for the terminal with one row for each file.
pub fn table(report: &Report) -> String {
    let mut text = String::new();
    for (language, section, columns) in sections(report) {
        let mut rows = header(language, &columns);
        for package in &section.packages {
            for file in &package.files {
                let name = format!("{}/{}", package.package, file.file);
                rows.push(row(&name, &file.counts, &columns));
            }
        }
        rows.extend(totals(section, &columns));
        aligned(&mut text, &rows);
        text.push('\n');
    }
    text + &by_hand(report)
}

/// The tests that need work, one on each line.
pub fn open_tests(report: &Report) -> String {
    let mut text = String::new();
    for package in report.packages() {
        for file in &package.files {
            let groups = [
                ("open", &file.open),
                ("conditional", &file.conditional),
                ("failed", &file.failed),
                ("did not run", &file.did_not_run),
            ];
            for (word, tests) in groups {
                for test in tests {
                    // Writing to a string does not fail.
                    let _ = writeln!(text, "{word} {}/{test}", package.package);
                }
            }
        }
    }
    text
}

/// The totals, with the files in a part that opens on a click.
pub fn markdown(report: &Report) -> String {
    let mut text = String::from("## Parity with Microsoft Agent Framework\n");
    if !report.problems.is_empty() {
        text.push_str("\nThe numbers are not reliable while there are problems:\n\n");
        for problem in &report.problems {
            let _ = writeln!(text, "- {problem}");
        }
    }
    for (language, section, columns) in sections(report) {
        let _ = writeln!(text, "\n### {language}\n");
        let mut rows = header("package", &columns);
        rows.extend(totals(section, &columns));
        piped(&mut text, &rows);
        for package in &section.packages {
            let _ = writeln!(text, "\n<details><summary>{}</summary>\n", package.package);
            let mut rows = header("file", &columns);
            let files = package.files.iter();
            rows.extend(files.map(|file| row(&file.file, &file.counts, &columns)));
            piped(&mut text, &rows);
            text.push_str("\n</details>\n");
        }
    }
    let by_hand = by_hand(report);
    if !by_hand.is_empty() {
        let _ = write!(text, "\n{by_hand}");
    }
    text
}

fn header(first: &str, columns: &[Column]) -> Rows {
    let names = columns.iter().map(|(name, _)| (*name).to_owned());
    vec![[first.to_owned()].into_iter().chain(names).collect()]
}

fn totals(section: &Section, columns: &[Column]) -> Rows {
    let packages = section.packages.iter();
    let mut rows: Rows = packages
        .map(|package| row(&package.package, &package.counts, columns))
        .collect();
    rows.push(row("all", &section.counts, columns));
    rows
}

fn row(name: &str, counts: &Counts, columns: &[Column]) -> Vec<String> {
    let number = |(_, count): &Column| count(counts).unwrap_or(0).to_string();
    let numbers = columns.iter().map(number);
    [name.to_owned()].into_iter().chain(numbers).collect()
}

fn aligned(text: &mut String, rows: &Rows) {
    let mut widths: Vec<usize> = Vec::new();
    for row in rows {
        widths.resize(widths.len().max(row.len()), 0);
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = cell.len().max(*width);
        }
    }
    for row in rows {
        for (index, (cell, width)) in row.iter().zip(&widths).enumerate() {
            let _ = if index == 0 {
                write!(text, "{cell:<width$}")
            } else {
                write!(text, "  {cell:>width$}")
            };
        }
        text.push('\n');
    }
}

fn piped(text: &mut String, rows: &Rows) {
    for (index, row) in rows.iter().enumerate() {
        let _ = writeln!(text, "| {} |", row.join(" | "));
        if index == 0 {
            let numbers = " ---: |".repeat(row.len().saturating_sub(1));
            let _ = writeln!(text, "| --- |{numbers}");
        }
    }
}
