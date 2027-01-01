//! Functions of formulas beyond the values of the engine of Microsoft: where random numbers come from, and what limits hold.

use std::time::{Duration, Instant};

use agent_framework_declarative::{
    Formula, FormulaClock, FormulaErrorKind, FormulaRandom, Number, Record, Value, WorkflowFactory,
    WorkflowState,
};
use serde_json::json;

use crate::support::flow::{Flow, say};

fn choose(random: &FormulaRandom, formula: &str) -> Value {
    let formula = Formula::parse(formula).unwrap();
    let value = formula.evaluate_with(&Record::new(), &FormulaClock::default(), random);
    value.unwrap()
}

fn evaluate(names: &Record, formula: &str) -> Value {
    let formula = Formula::parse(formula).unwrap_or_else(|error| panic!("{formula}: {error}"));
    let value = formula.evaluate(names);
    value.unwrap_or_else(|error| panic!("{}: {error}", formula.text()))
}

const CHOICES: &str =
    "[Rand(), RandBetween(1, 1000000), GUID(), Concat(Shuffle(Sequence(20)), Value, \",\")]";

#[test]
fn the_same_seed_gives_the_same_choices() {
    let random = FormulaRandom::seeded(7);
    let first = choose(&random, CHOICES);
    let second = choose(&random, CHOICES);
    assert_ne!(first, second);
    let again = FormulaRandom::seeded(7);
    assert_eq!(choose(&again, CHOICES), first);
    // A clone goes on from the same place.
    assert_eq!(choose(&again.clone(), CHOICES), second);
    assert_eq!(choose(&again, CHOICES), second);
    assert_ne!(choose(&FormulaRandom::seeded(8), CHOICES), first);
    assert_ne!(choose(&FormulaRandom::default(), CHOICES), first);
    let shown = format!("{:?}", FormulaRandom::seeded(123_456_789));
    assert!(!shown.contains("123456789"), "{shown}");
}

#[test]
fn random_values_stay_between_their_ends() {
    let random = FormulaRandom::seeded(1);
    let count = |formula: &str| choose(&random, &format!("CountRows(Distinct({formula}, Value))"));
    // Each number comes, and no other one.
    assert_eq!(count("ForAll(Sequence(500), RandBetween(-2, 2))"), 5.into());
    let outside = "CountIf(ForAll(Sequence(500), RandBetween(-2, 2)), Value < -2 || Value > 2)";
    assert_eq!(choose(&random, outside), 0.into());
    let outside = "CountIf(ForAll(Sequence(500), Rand()), Value < 0 || Value >= 1)";
    assert_eq!(choose(&random, outside), 0.into());
    // Six orders of three rows.
    let orders = "ForAll(Sequence(200), Concat(Shuffle([1, 2, 3]), Value))";
    assert_eq!(count(orders), 6.into());
    assert_eq!(count("ForAll(Sequence(500), GUID())"), 500.into());
    let wide = "RandBetween(-1e28, 1e28)";
    assert_ne!(choose(&random, wide), choose(&random, wide));
}

fn set(name: &str, value: &str) -> serde_json::Value {
    json!({"kind": "SetVariable", "variable": format!("Local.{name}"), "value": value})
}

/// A step that runs again after a crash must not decide in another way.
#[tokio::test]
async fn a_restart_does_not_choose_again() {
    let definition = json!({"actions": [
        set("before", "=GUID()"),
        {"kind": "Question", "prompt": "?", "variable": "Local.answer"},
        set("after", "=GUID()"),
        set("number", "=RandBetween(1, 1000000000)"),
    ]});
    let flow = Flow::with(WorkflowFactory::new(), definition.clone());
    let asked = flow.run(json!({})).await;
    let id = asked.questions()[0].request_id.clone();
    let mut seen = Vec::new();
    for _ in 0..2 {
        let next = WorkflowFactory::new().workflow_from_value(&definition.clone().into());
        let (_, ran) = flow.restored(next.unwrap(), |_| {}, &id, say("on")).await;
        seen.push(ran.get("Local").clone());
    }
    seen.push(flow.answer(&id, say("on")).await.get("Local").clone());
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    assert_ne!(seen[0]["before"], seen[0]["after"]);
}

#[tokio::test]
async fn each_run_has_own_numbers_without_a_seed() {
    let definition = json!({"actions": [set("id", "=GUID()")]});
    let first = async |factory: &WorkflowFactory| {
        let flow = Flow::with(factory.clone(), definition.clone());
        flow.run(json!({})).await.get("Local.id").clone()
    };
    let usual = WorkflowFactory::new();
    assert_ne!(first(&usual).await, first(&usual).await);
    let seeded = WorkflowFactory::new().formula_random(FormulaRandom::seeded(3));
    assert_eq!(first(&seeded).await, first(&seeded).await);
}

/// The states of Python and of older versions have no random numbers, and a broken entry must not stop a run.
#[test]
fn a_state_without_a_place_for_random_numbers_gets_one() {
    let state = WorkflowState::new(Record::new()).unwrap();
    let place = "_declarative_random_state";
    let saved = state.to_json();
    assert!(saved.contains_key(place));
    let next = |saved| {
        let state =
            WorkflowState::from_json(&saved, agent_framework_declarative::StateLimits::default());
        state.unwrap().eval("=GUID()").unwrap()
    };
    assert_eq!(next(saved.clone()), next(saved.clone()));
    for wrong in [
        json!(null),
        json!([]),
        json!({"seed": "x", "used": 1}),
        json!({"seed": "1", "used": -1}),
        json!({"seed": 5}),
    ] {
        let mut saved = saved.clone();
        saved.insert(place.to_owned(), wrong);
        assert_ne!(next(saved.clone()), next(saved));
    }
    // An author cannot read the seed.
    assert_eq!(state.eval(&format!("={place}")).unwrap(), Value::Blank);
    assert!(!state.names().contains(place));
}

/// Rows and fields of new tables need memory, also when the end result is only a number.
#[test]
fn a_function_for_tables_cannot_go_around_the_limit() {
    let row = |index: u32| -> Value {
        let fields = (0..20).map(|field| (format!("f{field}"), Value::from(index % (field + 1))));
        Value::Record(fields.collect())
    };
    let names = Record::new()
        .with("rows", (0..500).map(row).collect::<Vec<_>>())
        .with(
            "wide",
            (0..5_000)
                .map(|field| (format!("w{field}"), field))
                .collect::<Record>(),
        )
        .with("numbers", vec![1; 5_000])
        .with("text", "a,".repeat(5_000));
    let start = Instant::now();
    for each in [
        "AddColumns(rows, x, 1)",
        "AddColumns(wide, x, 1)",
        "ColumnNames(wide)",
        "Distinct(numbers, Value)",
        "DropColumns(rows, f0)",
        "ForAll(numbers, 1)",
        "Patch(wide, wide)",
        "RenameColumns(rows, f0, x)",
        "Sequence(5000)",
        "ShowColumns(rows, f1, f2)",
        "Shuffle(numbers)",
        "Sort(rows, f3)",
        "SortByColumns(rows, f3, SortOrder.Descending, f4)",
        "SortByColumns(rows, f3, [2, 1])",
        "Split(text, \",\")",
        "Summarize(rows, f19, CountRows(ThisGroup) As n)",
        "Abs(numbers)",
        "Concatenate(numbers, \"a\")",
        "Log(numbers, 2)",
        "IfError(Error(ForAll(numbers, {Kind: 1})), CountRows(AllErrors))",
        "PlainText(text)",
        "EncodeHTML(text)",
        "EncodeUrl(text)",
        "Rand()",
        "StdevP(numbers, Value)",
    ] {
        // The result of each row is small, and the work before it counts.
        let formula =
            format!("CountRows(ForAll(Sequence(50000), ForAll(Sequence(100), IsEmpty([{each}]))))");
        let error = Formula::parse(&formula)
            .unwrap()
            .evaluate(&names)
            .unwrap_err();
        assert_eq!(error.kind(), FormulaErrorKind::Limit, "{each}: {error}");
        assert!(start.elapsed() < Duration::from_mins(2), "{each} is slow");
    }
}

/// One replacement is little work, also in a text with many places.
#[test]
fn a_replacement_of_one_place_counts_one_time() {
    let names = Record::new()
        .with("text", "a".repeat(6_000))
        .with("new", "b".repeat(6_000));
    let eval = |formula: &str| Formula::parse(formula).unwrap().evaluate(&names);
    let one = eval("Len(Substitute(text, \"a\", new, 1))").unwrap();
    assert_eq!(one, Value::from(11_999));
    let all = eval("Len(Substitute(text, \"a\", new))").unwrap_err();
    assert_eq!(all.kind(), FormulaErrorKind::Limit);
}

#[test]
fn a_long_page_takes_linear_time() {
    let start = Instant::now();
    for part in [
        "<",
        "< ",
        "<br ",
        "<br >",
        "<header>",
        "<header></header>",
        "<!--",
        "<!-- --",
        "<td/",
        "&",
        "&#",
        "&amp",
        "&amp;",
        "<div / ",
        "<script >x</ script",
    ] {
        let names = Record::new().with("page", part.repeat(1_000_000 / part.len()));
        for formula in ["Len(PlainText(page))", "Len(EncodeHTML(page))"] {
            evaluate(&names, formula);
        }
        assert!(start.elapsed() < Duration::from_mins(1), "{part} is slow");
    }
}

#[test]
fn a_record_gives_its_columns_by_name() {
    let record = Record::new().with("first name", "Ada").with("age", 36);
    let names = Record::new().with("person", record);
    let value = |formula: &str| evaluate(&names, formula);
    assert_eq!(value("Column(person, \"first name\")"), "Ada".into());
    assert_eq!(value("Column(person, \"city\")"), Value::Blank);
    assert_eq!(value("Column(Blank(), \"city\")"), Value::Blank);
    assert_eq!(
        value("ColumnNames(person)"),
        vec!["first name", "age"].into()
    );
    assert_eq!(value("ColumnNames(Blank())"), Value::Blank);
    let formula = "Concat(ColumnNames(person), Value & \"=\" & Column(person, Value), \", \")";
    assert_eq!(value(formula), "first name=Ada, age=36".into());
    assert_eq!(value("IsError(Column([1], \"Value\"))"), true.into());
}

/// The columns of a row come from data, so rows of one table can have other columns.
#[test]
fn a_row_can_miss_a_column() {
    let names = json!({"rows": [{"a": 1, "b": 2}, {"b": 3}, {}, 7]});
    let Value::Record(names) = Value::from(names) else {
        panic!("a record");
    };
    let json = |formula: &str| evaluate(&names, formula).to_json();
    assert_eq!(
        json("ShowColumns(rows, b, a)"),
        json!([{"b": 2, "a": 1}, {"b": 3, "a": null}, {"b": null, "a": null}, 7])
    );
    assert_eq!(
        json("RenameColumns(rows, a, c)"),
        json!([{"c": 1, "b": 2}, {"b": 3}, {}, {"Value": 7}])
    );
    assert_eq!(
        json("SortByColumns(rows, b, SortOrder.Descending)"),
        json!([{"b": 3}, {"a": 1, "b": 2}, {}, 7])
    );
    assert_eq!(
        json("Summarize(rows, a, CountRows(ThisGroup) As n)"),
        json!([{"a": 1, "n": 1}, {"a": null, "n": 3}])
    );
}

/// A name of a column is a text of the definition, never a formula.
#[test]
fn a_column_is_a_fixed_name() {
    for formula in [
        "DropColumns([{a: 1}], \"a\" & \"\")",
        "ShowColumns([{a: 1}], Upper(\"a\"))",
        "SortByColumns([{a: 1}], 1)",
        "Summarize([{a: 1}], Sum(ThisGroup, a))",
    ] {
        let error = Formula::parse(formula).unwrap().evaluate(&Record::new());
        assert!(error.is_err(), "{formula}");
    }
}

/// An error of the program never shows a value. The function `Error` shows the text that its author wrote.
#[test]
fn an_error_shows_only_the_text_of_the_author() {
    let names = Record::new().with("secret", "s3cr3t");
    let error = |formula: &str| {
        let error = Formula::parse(formula).unwrap().evaluate(&names);
        error.unwrap_err()
    };
    for (formula, shown) in [
        ("1 + Error(\"No stock\")", "No stock (line 1, column 5)"),
        (
            "Error({Kind: 1, Message: \"Late\"})",
            "Late (line 1, column 1)",
        ),
    ] {
        assert_eq!(error(formula).to_string(), shown);
    }
    // The formula itself can read the whole text.
    let caught = "IfError(Error(\"No \" & secret), FirstError.Message)";
    assert_eq!(evaluate(&names, caught), "No s3cr3t".into());
    for formula in [
        "Error(secret)",
        "Error(\"No \" & secret)",
        "Error({Kind: 1, Message: secret})",
        "Error([{Kind: 1, Message: \"x\"}, {Kind: 1, Message: secret}])",
        "GUID(secret)",
        "Hex2Dec(secret)",
        "UniChar(secret)",
        "Ln(secret)",
        "Error({Kind: secret})",
        "AddColumns(secret, a, 1)",
        "Patch({a: 1}, secret)",
        "SortByColumns([{a: secret}, {a: 1}], a)",
        "SortByColumns([{a: secret}], a, [secret, secret])",
        "Summarize([{a: {b: secret}}], a)",
        "StdevP(secret)",
        "IfError(GUID(secret), Error(FirstError.Message))",
    ] {
        let error = error(formula);
        let error = format!("{error} {error:?}");
        assert!(!error.contains("s3cr3t"), "{formula}: {error}");
    }
}

#[test]
fn large_and_small_numbers_do_not_break_a_function() {
    let largest = Value::from(Number::parse("79228162514264337593543950335").unwrap());
    let names = Record::new()
        .with("large", largest)
        .with("float", Value::float(1e300))
        .with("least", i64::MIN);
    for number in ["large", "-large", "float", "-float", "least"] {
        for function in [
            "Acos(?)",
            "Acot(?)",
            "Asin(?)",
            "Atan(?)",
            "Atan2(?, ?)",
            "Cos(?)",
            "Cot(?)",
            "Dec2Hex(?)",
            "Dec2Hex(1, ?)",
            "Degrees(?)",
            "Error({Kind: ?})",
            "Exp(?)",
            "Hex2Dec(?)",
            "Ln(?)",
            "Log(?, ?)",
            "Log(2, ?)",
            "Radians(?)",
            "RandBetween(?, ?)",
            "RandBetween(-large, large)",
            "Sin(?)",
            "StdevP(?, 1)",
            "Tan(?)",
            "UniChar(?)",
            "VarP(?, 1)",
            "Sequence(?)",
        ] {
            let formula = Formula::parse(&function.replace('?', number)).unwrap();
            // A value or an error, and no panic.
            let _ = formula.evaluate(&names);
        }
    }
}

/// An empty table would send the workflow to the wrong branch.
#[test]
fn a_search_in_an_unknown_column_is_an_error() {
    let names = Record::new();
    let run = |formula: &str| Formula::parse(formula).unwrap().evaluate(&names);
    let error = run("Search([{city: \"Rome\"}], \"Rome\", ctiy)").unwrap_err();
    assert!(error.to_string().contains("ctiy"), "{error}");
    // A row can miss a column that another one has, and a table without rows has no known columns.
    for (formula, count) in [
        (
            "CountRows(Search([{city: \"Rome\"}, {name: \"Romeo\"}], \"Rome\", city))",
            1,
        ),
        ("CountRows(Search([], \"Rome\", city))", 0),
        // As in Python, where the name is a text.
        (
            "CountRows(Search([{city: \"Rome\"}], \"Rome\", \"ctiy\"))",
            0,
        ),
    ] {
        assert_eq!(run(formula), Ok(count.into()), "{formula}");
    }
}

/// As floating point numbers both large numbers are the same one.
#[test]
fn the_order_does_not_change_which_numbers_are_equal() {
    let large = 9_007_199_254_740_992_i64;
    let values = [
        Value::from(large),
        Value::float(9_007_199_254_740_992.0),
        Value::from(large + 1),
    ];
    for order in [[0, 1, 2], [1, 0, 2], [2, 1, 0], [1, 2, 0]] {
        let rows = order.map(|place| Record::new().with("n", values[place].clone()).into());
        let names = Record::new().with("rows", Vec::<Value>::from(rows));
        for formula in [
            "CountRows(Distinct(rows, n))",
            "CountRows(Summarize(rows, n))",
            "CountRows(Distinct(rows, ThisRecord))",
        ] {
            assert_eq!(evaluate(&names, formula), 2.into(), "{formula} {order:?}");
        }
    }
    // The numbers of JSON and the ones of a formula are equal, and so are the two zeros.
    let rows = vec![Value::float(0.1), Value::float(-0.0), Value::float(1e300)];
    let names = Record::new().with("rows", rows);
    let all = "CountRows(Distinct(Table(rows, [0.1, 0, 1]), Value))";
    assert_eq!(evaluate(&names, all), 4.into());
}

#[test]
fn a_function_over_a_table_takes_one_formula() {
    for name in ["Sum", "Average", "Min", "Max", "VarP", "StdevP"] {
        let formula = format!("{name}([{{price: 10}}], price, 100)");
        let result = Formula::parse(&formula).unwrap().evaluate(&Record::new());
        assert!(result.is_err(), "{formula}");
        evaluate(&Record::new(), &format!("{name}(1, 2, 100)"));
    }
}

#[test]
fn a_wrong_hour_keeps_its_own_error() {
    let names = Record::new();
    for call in ["DateTime(2025, 1, 1, 1/0, 0, 0)", "Time(1/0, 0, 0)"] {
        let kind = evaluate(&names, &format!("IfError({call}, FirstError.Kind)"));
        assert_eq!(kind, 13.into(), "{call}");
    }
}

/// The row after the last one can be too large for a number.
#[test]
fn a_sequence_calculates_only_its_rows() {
    let large = "50000000000000000000000000000";
    let first = evaluate(
        &Record::new(),
        &format!("First(Sequence(1, {large}, {large})).Value = {large}"),
    );
    assert_eq!(first, true.into());
}
