//! The language of formulas beyond the tests of Microsoft.

use agent_framework_declarative::{Formula, FormulaErrorKind, Record, Value, from_yaml};

fn names() -> Record {
    let names = "
Local:
  count: 3
  price: 2.5
  name: Alice
  empty: ''
  flag: true
  list: [3, 1, 2]
  people:
    - {name: Bob, age: 30}
    - {name: Alice, age: 25}
    - {name: Carol}
";
    match from_yaml(names) {
        Ok(Value::Record(names)) => names,
        other => panic!("{other:?}"),
    }
}

fn eval(formula: &str) -> Value {
    let formula = Formula::parse(formula).unwrap_or_else(|error| panic!("{formula}: {error}"));
    formula
        .evaluate_or_blank(&names())
        .unwrap_or_else(|error| panic!("{}: {error}", formula.text()))
}

fn fails(formula: &str) -> (FormulaErrorKind, String) {
    let result = Formula::parse(formula).and_then(|formula| formula.evaluate_or_blank(&names()));
    match result {
        Ok(value) => panic!("{formula} gives {value:?}"),
        Err(error) => (error.kind(), error.to_string()),
    }
}

fn yaml(text: &str) -> Value {
    from_yaml(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One table with one line for each case."
)]
fn each_function_gives_its_value() {
    let cases = [
        // Strength of the operators.
        ("1 + 2 * 3 ^ 2", "19"),
        ("-2 ^ 2", "-4"),
        ("2 ^ -1", "0.5"),
        ("7 - 2 - 1", "4"),
        ("50%", "0.5"),
        ("1 + 1 = 2 && !(1 > 2)", "true"),
        ("Not false Or false", "true"),
        ("0.1 + 0.2 = 0.3", "true"),
        ("\"a\" & 1 + 1 & true", "a2true"),
        // Texts.
        (
            "$\"{{{Local.name}}} is {If(true, \"}\", \"x\")} \"\"ok\"\"\"",
            "'{Alice} is } \"ok\"'",
        ),
        ("Proper(\"hello WORLD\")", "Hello World"),
        ("Trim(\"  a   b \")", "a b"),
        ("TrimEnds(\"  a   b \")", "a   b"),
        ("Len(\"né🏛\")", "3"),
        (
            "Left(\"né🏛x\", 3) & Right(\"xyz\", 1) & Mid(\"abcd\", 2, 2)",
            "né🏛zbc",
        ),
        ("Replace(\"abcdef\", 2, 3, \"-\")", "a-ef"),
        ("Substitute(\"a-b-c\", \"-\", \"+\")", "a+b+c"),
        ("Substitute(\"a-b-c\", \"-\", \"+\", 2)", "a-b+c"),
        ("Split(\"a,b\", \",\")", "[a, b]"),
        (
            "StartsWith(\"Hello\", \"HE\") && EndsWith(\"Hello\", \"LO\")",
            "true",
        ),
        ("Find(\"l\", \"héllo\", 4)", "4"),
        ("Find(\"L\", \"hello\")", "~"),
        ("Char(65)", "A"),
        ("Value(\" 12.50 \") + 1", "13.5"),
        ("Value(\"\")", "~"),
        ("Boolean(\"True\")", "true"),
        ("Text(2.50)", "'2.5'"),
        // Numbers.
        ("Mod(-1, 3)", "2"),
        ("Mod(5.5, 2)", "1.5"),
        (
            "Round(2.5, 0) + RoundUp(1.21, 1) + RoundDown(1.29, 1)",
            "5.5",
        ),
        ("Round(1250, -2)", "1300"),
        ("Int(-1.5)", "-2"),
        ("Trunc(-1.5)", "-1"),
        ("Abs(-3)", "3"),
        ("Sqrt(9)", "3"),
        ("Power(2, 10)", "1024"),
        ("Sum(1, 2, 3)", "6"),
        ("Sum(Local.list)", "6"),
        ("Sum(Local.people, age)", "55"),
        ("Average(Local.people, age)", "27.5"),
        ("Max(Local.list) - Min(Local.list)", "2"),
        ("Count(Local.list) + CountA([1, \"x\", Blank()])", "5"),
        // Conditions.
        ("If(false, 1, Local.count = 3, 2, 3)", "2"),
        ("If(false, 1)", "~"),
        ("Switch(Local.name, \"Bob\", 1, \"Alice\", 2, 9)", "2"),
        ("Switch(Local.name, \"Bob\", 1, 9)", "9"),
        ("Coalesce(Local.unknown, Local.empty, \"x\")", "x"),
        ("IfError(1 / 0, 7)", "7"),
        ("IfError(5, 7)", "5"),
        ("IsError(Value(\"x\"))", "true"),
        ("With({a: 2, b: 3}, a * b)", "6"),
        ("IsEmpty([]) && IsEmpty(Blank()) && !IsEmpty([1])", "true"),
        // Tables.
        ("[1, \"a\", {b: true}]", "[1, a, {b: true}]"),
        ("Table({a: 1}, [{a: 2}])", "[{a: 1}, {a: 2}]"),
        (
            "First(Local.people).name & Last(Local.people).name",
            "BobCarol",
        ),
        ("First(Local.list) + First([5]).Value", "8"),
        ("FirstN(Local.list, 2)", "[3, 1]"),
        ("LastN(Local.list)", "[2]"),
        ("Index(Local.list, 2)", "1"),
        ("CountRows(Filter(Local.people, age > 26))", "1"),
        ("CountIf(Local.people, age > 20, name <> \"Bob\")", "1"),
        ("LookUp(Local.people, name = \"Alice\", age)", "25"),
        ("LookUp(Local.people, name = \"Nobody\")", "~"),
        ("Sort(Local.list, Value)", "[1, 2, 3]"),
        (
            "Sort(Local.people, age, SortOrder.Descending).name",
            "[Bob, Alice, Carol]",
        ),
        ("Distinct([1, 2, 1], Value)", "[1, 2]"),
        ("Sequence(3, 10, 5)", "[10, 15, 20]"),
        ("Search(Local.people, \"AL\", name).age", "[25]"),
        ("Concat(Local.people, name, \", \")", "'Bob, Alice, Carol'"),
        (
            "Concat(ForAll(Local.people, $\"- {name}\"), Value, \"\n\")",
            "\"- Bob\\n- Alice\\n- Carol\"",
        ),
        (
            "ForAll([1, 2], ForAll([10], Value + ThisRecord.Value))",
            "[[20], [20]]",
        ),
        ("2 in Local.list", "true"),
        ("\"BOB\" in Local.people.name", "true"),
        ("\"BOB\" exactin Local.people.name", "false"),
        // Names.
        ("Local.'name'", "Alice"),
        ("Local.unknown.more", "~"),
        ("Local.unknown + 1", "1"),
        ("Local.count /* a ) */ // the end (", "3"),
    ];
    for (formula, expected) in cases {
        assert_eq!(eval(formula), yaml(expected), "{formula}");
    }
}

#[test]
fn an_error_names_its_place_and_no_value() {
    use FormulaErrorKind::{Function, Syntax, Value};
    let cases = [
        (
            "Trace(1, 2)",
            Function,
            "The function 'Trace' is not supported (line 1, column 1)",
        ),
        (
            "upper(\"a\")",
            Function,
            "The function 'upper' is not supported (line 1, column 1)",
        ),
        (
            "If(true, 1,\n  Launch(\"x\"))",
            Function,
            "The function 'Launch' is not supported (line 2, column 3)",
        ),
        (
            "Collections.Clear(1)",
            Function,
            "The function 'Clear' is not supported (line 1, column 12)",
        ),
        (
            "Text(1, \"0.00\", \"de\", 4)",
            Function,
            "The function 'Text' takes 1 to 3 arguments, but there are 4. (line 1, column 1)",
        ),
        (
            "Left(\"a\")",
            Function,
            "The function 'Left' takes 2 arguments, but there are 1. (line 1, column 1)",
        ),
        (
            "1 +",
            Syntax,
            "The formula ends too early (line 1, column 4)",
        ),
        ("(1", Syntax, "A ')' is missing (line 1, column 3)"),
        (
            "\"a\" \"b\"",
            Syntax,
            "There is a text at a wrong place (line 1, column 5)",
        ),
        (
            "Set(a, 1); 2",
            Function,
            "The function 'Set' is not supported (line 1, column 1)",
        ),
        (
            "1; 2",
            Syntax,
            "There is ';' at a wrong place (line 1, column 2)",
        ),
        (
            "\"open",
            Syntax,
            "The quotation mark has no partner (line 1, column 1)",
        ),
        (
            "$\"a {1\"",
            Syntax,
            "The quotation mark has no partner (line 1, column 7)",
        ),
        (
            "$\"a } b\"",
            Syntax,
            "The '}' has no partner. Write '}}' for the character (line 1, column 5)",
        ),
        (
            "1 /* open",
            Syntax,
            "The comment has no end (line 1, column 3)",
        ),
        (
            "1 § 2",
            Syntax,
            "The character '§' has no meaning here (line 1, column 3)",
        ),
        (
            "{a: 1, a: 2}",
            Syntax,
            "The field 'a' is there two times (line 1, column 8)",
        ),
        ("", Syntax, "The formula ends too early (line 1, column 1)"),
        (
            "Local.name + 1",
            Value,
            "The text is not a number (line 1, column 14)",
        ),
        (
            "Local.name = 1",
            Value,
            "A text and a number cannot be compared (line 1, column 14)",
        ),
        (
            "1 / 0",
            Value,
            "The formula divides by zero (line 1, column 5)",
        ),
        (
            "If(Local.name, 1, 2)",
            Value,
            "The text is not true or false (line 1, column 9)",
        ),
        (
            "\"x\" & Local.people",
            Value,
            "There is a table, but a text is necessary (line 1, column 12)",
        ),
        (
            "Upper({a: 1})",
            Value,
            "There is a record, but a text is necessary (line 1, column 7)",
        ),
        (
            "CountRows(3)",
            Value,
            "There is a number, but a table is necessary (line 1, column 1)",
        ),
        (
            "Local.name.first",
            Value,
            "There is a text without the field 'first' (line 1, column 11)",
        ),
        (
            "Index([1], 2)",
            Value,
            "The table has no row at this place (line 1, column 1)",
        ),
    ];
    for (formula, kind, message) in cases {
        assert_eq!(fails(formula), (kind, message.to_owned()), "{formula}");
    }
}

/// A formula from outside must not stop the program: not with its length, its depth, or the size of its result.
#[test]
fn a_hostile_formula_stops_at_a_limit() {
    let long = format!("1{}", " + 1".repeat(3_000));
    assert_eq!(fails(&long).0, FormulaErrorKind::Limit);
    for (open, close) in [
        ("(", ")"),
        ("!", ""),
        ("-", ""),
        ("[", "]"),
        ("Upper(", ")"),
    ] {
        let deep = format!("{}true{}", open.repeat(1_000), close.repeat(1_000));
        assert_eq!(fails(&deep).0, FormulaErrorKind::Limit, "{open}");
    }
    assert_eq!(
        fails(&format!("a{}", ".a".repeat(1_000))).0,
        FormulaErrorKind::Limit
    );
    // A long chain needs no depth.
    assert_eq!(
        eval(&format!("1{}", " + 1".repeat(2_000))),
        Value::from(2_001)
    );

    // Each level makes the text ten times as long.
    let mut growing = "\"xxxxxxxxxx\"".to_owned();
    for _ in 0..9 {
        growing = format!("With({{a: {growing}}}, a & a & a & a & a & a & a & a & a & a)");
    }
    assert_eq!(fails(&growing).0, FormulaErrorKind::Limit);
    let mut rows = "[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]".to_owned();
    for _ in 0..9 {
        rows = format!("With({{a: {rows}}}, [a, a, a, a, a, a, a, a, a, a])");
    }
    assert_eq!(fails(&rows).0, FormulaErrorKind::Limit);
    let loops = "ForAll(Sequence(50000), Sequence(50000))";
    assert_eq!(fails(loops).0, FormulaErrorKind::Limit);
    assert_eq!(
        fails(&format!("IfError({loops}, 1)")).0,
        FormulaErrorKind::Limit
    );
}

#[test]
fn a_name_that_is_not_there_is_an_error_when_the_program_wants_that() {
    let formula = Formula::parse("Env.KEY").expect("a formula");
    let error = formula.evaluate(&names()).expect_err("no such name");
    assert_eq!(error.kind(), FormulaErrorKind::Name);
    assert_eq!(formula.evaluate_or_blank(&names()), Ok(Value::Blank));
}

/// Reading a long value again for each row is work, too, also when the result is small.
#[test]
fn a_formula_that_reads_a_long_value_often_stops_at_a_limit() {
    let mut names = Record::new();
    names.insert("text", "x".repeat(1_000_000));
    names.insert("rows", vec![1; 100_000]);
    let start = std::time::Instant::now();
    for each in [
        "text = text",
        "text = 1",
        "IsError(text < text)",
        "IsError(Value(text))",
        "IsError(!text)",
        "IsError(-text)",
        "Switch(text, text, 1)",
        "MessageText(text)",
        "Count(rows)",
        "CountA(rows)",
        "Len(Concat(rows))",
    ] {
        let formula = Formula::parse(&format!("CountRows(ForAll(Sequence(50000), {each}))"));
        let error = formula.unwrap().evaluate(&names).unwrap_err();
        let is_known = matches!(
            error.kind(),
            FormulaErrorKind::Limit | FormulaErrorKind::Value
        );
        assert!(is_known, "{each}: {error}");
    }
    assert!(start.elapsed().as_secs() < 30);
}

#[test]
fn a_column_with_both_kinds_of_numbers_has_one_order() {
    // Three decimals that are the same floating point number, and this number itself.
    let near = [
        "0.1000000000000000000000000003",
        "0.1000000000000000000000000001",
        "0.1000000000000000000000000002",
    ];
    let mut rows: Vec<Value> = Vec::new();
    for index in 0..600_u32 {
        rows.push(match index % 4 {
            3 => Value::float(0.1),
            _ => near
                .get(index as usize % 3)
                .and_then(|text| agent_framework_declarative::Number::parse(text))
                .map_or(Value::Blank, Value::from),
        });
        rows.push(Value::from(index));
    }
    let names = Record::new().with("rows", rows);
    let sorted = Formula::parse("Sort(rows, Value)").unwrap();
    let sorted = sorted.evaluate(&names).unwrap();
    let sorted = sorted.as_table().unwrap();
    let numbers: Vec<_> = sorted.iter().filter_map(Value::as_number).collect();
    assert_eq!(numbers.len(), 1_200);
    assert!(numbers.is_sorted_by_key(|number| number.as_f64()));
}

#[test]
fn equal_values_are_one_value_for_distinct() {
    let one = Value::float(1.0);
    let names = Record::new().with(
        "rows",
        vec![
            Value::from(1),
            one,
            Value::from("1"),
            Value::Blank,
            true.into(),
            Value::Blank,
        ],
    );
    let distinct = Formula::parse("Distinct(rows, ThisRecord)").unwrap();
    assert_eq!(distinct.evaluate(&names), Ok(yaml("[1, '1', ~, true]")));
    assert_eq!(
        eval("Distinct([{a: 1, b: 2}, {b: 2, a: 1}, [1], [1, 1]], ThisRecord)"),
        yaml("[{a: 1, b: 2}, [1], [1, 1]]")
    );
}

/// Text in single quotes is a name for the parser, and `Concat` takes it as a text. A name of the program changes nothing.
#[test]
fn a_text_in_single_quotes_does_not_take_the_place_of_the_next_one() {
    let Value::Record(names) = yaml("{first: A, rows: [1, 2]}") else {
        panic!("a record");
    };
    for (rest, joined) in [
        ("\"second\"", "firstsecond"),
        ("\"second\", 'third', 4", "firstsecondthird4"),
        ("rows", "first12"),
    ] {
        let formula = Formula::parse(&format!("Concat('first', {rest})")).unwrap();
        let value = formula.evaluate_or_blank(&names).unwrap();
        assert_eq!(value, Value::from(joined), "{rest}");
    }
    let same = Formula::parse("Concat('first', \"b\") = Concatenate('first', \"b\")").unwrap();
    assert_eq!(same.evaluate_or_blank(&names).unwrap(), Value::from(true));
}
