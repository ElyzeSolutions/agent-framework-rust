//! Each function against the engine of Microsoft.
//!
//! Each line of the files in `powerfx/` is a formula and the value that the engine of Microsoft gave for it: the package `powerfx` 0.0.34
//! of Python, with the language `en-US` and the time zone of Berlin. `different.txt` has the formulas where this crate gives another value
//! on purpose: the formula, the value of this crate, the one of Microsoft, and the reason.

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::Clock;
use agent_framework_declarative::{
    Formula, FormulaClock, FormulaRandom, Record, Value, WorkflowFactory,
};
use serde_json::json;

/// Noon in London on the last day of 2026.
struct Noon;

impl Clock for Noon {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_hours(499_644)
    }
}

pub(crate) fn clock(zone: &str) -> FormulaClock {
    FormulaClock::new(Noon).time_zone(zone).unwrap()
}

/// The value as it stands in the files.
fn result(formula: &str) -> String {
    let clock = clock("Europe/Berlin");
    let value = Formula::parse(formula).and_then(|formula| {
        formula.evaluate_with(&Record::new(), &clock, &FormulaRandom::default())
    });
    match value {
        Ok(value) => shown(&value),
        Err(_) => "error".to_owned(),
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::Blank => "blank".to_owned(),
        Value::Table(rows) => {
            // Python makes values of the rows when the table has only one column.
            let row = |row: &Value| match row {
                Value::Record(row) if row.len() == 1 => {
                    row.iter().next().map(|(_, value)| shown(value))
                }
                Value::Record(_) => None,
                value => Some(shown(value)),
            };
            let single: Option<Vec<_>> = rows.iter().map(row).collect();
            let rows = single.unwrap_or_else(|| rows.iter().map(shown).collect());
            format!("[{}]", rows.join(", "))
        }
        Value::Record(record) => {
            let fields = record.iter().map(|(name, value)| (name, shown(value)));
            let fields: BTreeMap<_, _> = fields.collect();
            let fields: Vec<_> = fields
                .iter()
                .map(|(name, value)| format!("{name:?}: {value}"))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        Value::Number(number) => number.to_string(),
        value => value.to_json_text(),
    }
}

/// Microsoft counts parts of a day with floating point numbers, and each computer has its own last digit of a sine.
fn is_same(ours: &str, theirs: &str) -> bool {
    let json = |text: &str| serde_json::from_str(&text.replace("blank", "null")).ok();
    ours == theirs
        || match (json(ours), json(theirs)) {
            (Some(ours), Some(theirs)) => is_near(&ours, &theirs),
            _ => false,
        }
}

fn is_near(ours: &serde_json::Value, theirs: &serde_json::Value) -> bool {
    use serde_json::Value as Json;
    match (ours, theirs) {
        (Json::Number(ours), Json::Number(theirs)) => {
            let (ours, theirs) = (ours.as_f64().unwrap(), theirs.as_f64().unwrap());
            (ours - theirs).abs() < (theirs.abs() * 1e-13).max(1e-9)
        }
        (Json::Array(ours), Json::Array(theirs)) => {
            ours.len() == theirs.len() && ours.iter().zip(theirs).all(|(a, b)| is_near(a, b))
        }
        (Json::Object(ours), Json::Object(theirs)) => {
            let is_there = |(name, value)| ours.get(name).is_some_and(|it| is_near(it, value));
            ours.len() == theirs.len() && theirs.iter().all(is_there)
        }
        _ => ours == theirs,
    }
}

#[test]
fn each_formula_gives_the_value_of_microsoft() {
    let mut different: BTreeMap<&str, (&str, &str)> = include_str!("powerfx/different.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let parts: Vec<_> = line.split(" => ").collect();
            let [formula, ours, theirs] = parts[..] else {
                panic!("The line has not three parts: {line}");
            };
            (formula, (ours, theirs))
        })
        .collect();
    let files = [
        include_str!("powerfx/dates.txt"),
        include_str!("powerfx/encode.txt"),
        include_str!("powerfx/errors.txt"),
        include_str!("powerfx/languages.txt"),
        include_str!("powerfx/numbers.txt"),
        include_str!("powerfx/rows.txt"),
        include_str!("powerfx/tables.txt"),
        include_str!("powerfx/texts.txt"),
    ];
    let mut count = 0;
    let mut wrong = Vec::new();
    for line in files.iter().flat_map(|file| file.lines()) {
        if line.starts_with('#') {
            continue;
        }
        let (formula, theirs) = line.split_once(" => ").unwrap();
        let ours = result(formula);
        count += 1;
        let is_right = match different.remove(formula) {
            Some((wanted, known)) => ours == wanted && theirs == known && !is_same(&ours, theirs),
            None => is_same(&ours, theirs),
        };
        if !is_right {
            wrong.push(format!("{formula} => {ours} => {theirs}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} are wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(
        different.is_empty(),
        "These formulas are in no file: {different:?}"
    );
    assert!(count > 1800, "There are only {count} formulas");
}

fn at(zone: &str, formula: &str) -> Value {
    let formula = Formula::parse(formula).unwrap();
    formula
        .evaluate_with(&Record::new(), &clock(zone), &FormulaRandom::default())
        .unwrap()
}

#[test]
fn the_clock_and_its_zone_decide_what_today_is() {
    // Noon in London is the next day in the east of the Pacific Ocean.
    assert_eq!(at("Europe/Zurich", "Now()"), "2026-12-31T13:00:00".into());
    assert_eq!(at("Europe/Zurich", "Today()"), "2026-12-31".into());
    assert_eq!(at("Pacific/Kiritimati", "Today()"), "2027-01-01".into());
    assert_eq!(
        at("Pacific/Kiritimati", "IsToday(Date(2027, 1, 1))"),
        true.into()
    );
    assert_eq!(at("Pacific/Kiritimati", "TimeZoneOffset()"), (-840).into());
    assert_eq!(
        at("UTC", "Text(Now(), DateTimeFormat.UTC)"),
        "2026-12-31T12:00:00.000Z".into()
    );
    // The first moment of the hour that is not there moves too.
    assert_eq!(
        at("Europe/Zurich", "DateTime(2024, 3, 31, 2, 0, 0)"),
        "2024-03-31T03:00:00".into()
    );
    assert_eq!(
        at("UTC", "DateTime(2024, 3, 31, 2, 0, 0)"),
        "2024-03-31T02:00:00".into()
    );
    let error = FormulaClock::default()
        .time_zone("Europe/Nowhere")
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "The time zone 'Europe/Nowhere' is not known"
    );
}

#[test]
fn a_date_is_a_text_after_the_formula() {
    let value = at(
        "UTC",
        "{day: Date(2024, 1, 5), rows: [Time(1, 2, 3, 40), DateTime(2024, 1, 5, 0, 0, 0)]}",
    );
    let json = json!({
        "day": "2024-01-05",
        "rows": ["01:02:03.040", "2024-01-05T00:00:00"],
    });
    assert_eq!(value.to_json(), json);
    assert_eq!(value.get("day"), Some(&"2024-01-05".into()));
    // A formula reads the text again, so nothing is different after a restart.
    let names = Record::new().with("Saved", value);
    let formula = "DateDiff(Saved.day, Date(2024, 2, 5)) & \" \" & Text(Saved.day + 1, \"d mmmm\") & \" \" & Year(Saved.day)
        & \" \" & (Saved.day = Date(2024, 1, 5)) & \" \" & (Saved.day < Date(2024, 1, 6))";
    let formula = Formula::parse(formula).unwrap();
    let text = formula
        .evaluate_with(&names, &clock("UTC"), &FormulaRandom::default())
        .unwrap();
    assert_eq!(text, "31 6 January 2024 true true".into());
}

/// What `Text` writes in a language, `DateValue` reads in the same one.
#[test]
fn each_language_reads_its_own_dates() {
    let languages = [
        "en-US", "en-GB", "de-DE", "de-CH", "de-AT", "fr-FR", "fr-CH", "it-IT", "it-CH", "es-ES",
        "pt-PT", "pt-BR", "nl-NL",
    ];
    for language in languages {
        for format in [
            "DateTimeFormat.ShortDate",
            "DateTimeFormat.LongDate",
            "\"d mmm yyyy\"",
        ] {
            let formula = format!(
                "CountRows(Filter(Sequence(366, 0), DateValue(Text(Date(2024, 1, 1) + Value, {format}, \"{language}\"), \"{language}\") <> Date(2024, 1, 1) + Value))"
            );
            assert_eq!(
                at("Europe/Zurich", &formula),
                0.into(),
                "{language} {format}"
            );
        }
    }
    let tuesday = "DateValue(\"mar. 5 mars 2024\", \"fr-FR\")";
    assert_eq!(at("Europe/Zurich", tuesday), "2024-03-05".into());
}

#[test]
fn a_wrong_date_or_format_is_an_error_and_no_panic() {
    let big = "9".repeat(3000);
    let cases = [
        "Date(9999, 12, 31) + 1".to_owned(),
        "Date(1, 1, 1) - 1".to_owned(),
        "DateAdd(Now(), 1e28, TimeUnit.Hours)".to_owned(),
        "DateAdd(Now(), -1e28, TimeUnit.Years)".to_owned(),
        "DateTime(2024, 1, 1, 9223372036854775807, 9223372036854775807, 0)".to_owned(),
        "Date(2024, 9223372036854775807, -9223372036854775808)".to_owned(),
        "Time(9223372036854775807, 0, 0)".to_owned(),
        "DateAdd(Now(), 1, TimeUnit.Week)".to_owned(),
        "DateAdd(Now(), 1, \"weeks\")".to_owned(),
        "Weekday(Now(), StartOfWeek.Someday)".to_owned(),
        "Year({a: 1})".to_owned(),
        "Year(1e28)".to_owned(),
        "Text([1], \"0\")".to_owned(),
        "Text(Float(\"1e300\"), \"0\")".to_owned(),
        "Text(1e27, \"yyyy\")".to_owned(),
        format!("Text(1, \"{big}\")"),
        format!("DateValue(\"{big}-{big}-{big}\")"),
        format!("DateValue(\"{}\")", "1 ".repeat(2000)),
        format!("Text(Now(), \"ss.{}\")", "0".repeat(20)),
    ];
    for formula in cases {
        let formula = Formula::parse(&formula).unwrap();
        let result = formula.evaluate_with(
            &Record::new(),
            &clock("Europe/Zurich"),
            &FormulaRandom::default(),
        );
        let start: String = formula.text().chars().take(60).collect();
        assert!(result.is_err(), "{start} gives {result:?}");
    }
    let wide = format!("Len(Text(1, \"0E+{}\"))", "0".repeat(900));
    assert_eq!(at("UTC", &wide), 13.into());
}

#[tokio::test]
async fn a_workflow_takes_the_clock_of_the_program() {
    let factory = WorkflowFactory::new().formula_clock(clock("Pacific/Kiritimati"));
    let definition = json!({"actions": [
        {"kind": "SetVariable", "variable": "Local.day", "value": "=Today()"},
        {"kind": "SendActivity", "activity": "{Local.day} {Text(Now(), \"hh:mm\")}"},
    ]});
    let result = factory
        .workflow_from_value(&definition.into())
        .unwrap()
        .run(json!({}))
        .await
        .unwrap();
    assert_eq!(result.outputs::<String>(), ["2027-01-01 02:00"]);
}
