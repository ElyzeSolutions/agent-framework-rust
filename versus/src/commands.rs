//! What each command does.

use std::collections::BTreeMap;
use std::io::{Write, stdin, stdout};
use std::path::Path;
use std::process::Command;

use serde_json::{Value, to_value};
use versus::{
    Error, LoadedScenario, Mode, ModelServer, Program, Result, Runner, Script, Store, differences,
    normalize, play, sent_events,
};

const USAGE: &str = "usage:
  versus record [--check] [FILTER]        run the Python framework and save or check the results
  versus compare [FILTER] -- PROGRAM ...  run another runner and compare it with the saved results
  versus serve SCENARIO                   start the model server for one scenario
FILTER is a part of the name of a scenario. VERSUS_ROOT is the folder of this package, the default is `versus`.";

/// The most differences that one scenario shows.
const SHOWN: usize = 12;

/// Runs a command. `false` means that a comparison found a difference.
pub(crate) fn run(words: &[String]) -> Result<bool> {
    let root = std::env::var("VERSUS_ROOT").unwrap_or_else(|_| "versus".to_owned());
    let store = Store::new(root);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["record", "--check"] => record(&store, "", true),
        ["record", "--check", filter] => record(&store, filter, true),
        ["record"] => record(&store, "", false),
        ["record", filter] => record(&store, filter, false),
        ["compare", "--", program @ ..] => compare(&store, "", program),
        ["compare", filter, "--", program @ ..] => compare(&store, filter, program),
        ["serve", name] => serve(&store, name),
        _ => Err(Error::Usage(USAGE.to_owned())),
    }
}

/// Output goes to a terminal or a pipe. When it is closed, there is nobody to tell.
fn say(text: &str) {
    drop(writeln!(stdout(), "{text}"));
}

/// The scenarios that a person asked for. None is an error, because a wrong name would look like a success.
fn chosen(store: &Store, filter: &str) -> Result<Vec<LoadedScenario>> {
    let scenarios = store.scenarios(filter)?;
    if scenarios.is_empty() {
        return Err(Error::Usage(format!(
            "no scenario has {filter:?} in its name"
        )));
    }
    Ok(scenarios)
}

fn record(store: &Store, filter: &str, check: bool) -> Result<bool> {
    let scenarios = chosen(store, filter)?;
    // Two processes, because the order of a Python set changes from process to process.
    let mut first = Program::python(store.root())?;
    let mut second = Program::python(store.root())?;
    let mut good = check_events(&mut first, &scenarios)?;
    for scenario in &scenarios {
        let results = outcomes(&mut first, scenario)?;
        let again = outcomes(&mut second, scenario)?;
        let stable = report(
            &format!("{}: two runs are different", scenario.name),
            &results,
            &again,
        );
        let followed = results
            .values()
            .all(|outcome| outcome.get("problems").is_none());
        if !followed {
            say(&format!(
                "{}: the run does not follow the script",
                scenario.name
            ));
            for outcome in results.values() {
                say(&outcome
                    .get("problems")
                    .cloned()
                    .unwrap_or_default()
                    .to_string());
            }
        }
        let same = if check {
            let saved = store.expected(&scenario.name)?;
            let title = format!("{}: the saved result is out of date", scenario.name);
            let same = report(&title, &saved, &results);
            if same && saved != results {
                say(&format!("{title}: the type or the text of an error"));
            }
            saved == results
        } else {
            if stable && followed {
                store.save(&scenario.name, &results)?;
            }
            true
        };
        good = good && stable && followed && same;
    }
    for name in store.orphans()? {
        say(&format!("{name}: a saved result without a scenario"));
        good = false;
    }
    say(&format!(
        "{} scenarios, {}",
        scenarios.len(),
        if good { "all good" } else { "not good" }
    ));
    Ok(good)
}

/// Checks what the model server sends with the types of the real client.
fn check_events(python: &mut Program, scenarios: &[LoadedScenario]) -> Result<bool> {
    let mut good = true;
    for scenario in scenarios {
        for problem in python.check(&sent_events(scenario))? {
            say(&format!("{}: {problem}", scenario.name));
            good = false;
        }
    }
    Ok(good)
}

fn compare(store: &Store, filter: &str, program: &[&str]) -> Result<bool> {
    let Some((name, arguments)) = program.split_first() else {
        return Err(Error::Usage(USAGE.to_owned()));
    };
    let start = || Program::start(Command::new(name).args(arguments));
    let scenarios = chosen(store, filter)?;
    let mut runner = start()?;
    let mut same = 0;
    for scenario in &scenarios {
        match outcomes(&mut runner, scenario) {
            Ok(results) => {
                if report(&scenario.name, &store.expected(&scenario.name)?, &results) {
                    same += 1;
                }
            }
            Err(error) => {
                say(&format!("{}: {error}", scenario.name));
                // A late answer of this process must not count for the next scenario.
                runner = start()?;
            }
        }
    }
    say(&format!(
        "{same} of {} scenarios are the same",
        scenarios.len()
    ));
    Ok(same == scenarios.len())
}

/// The normalized outcome of each mode.
fn outcomes(runner: &mut dyn Runner, scenario: &LoadedScenario) -> Result<BTreeMap<String, Value>> {
    let mut results = BTreeMap::new();
    for mode in &scenario.scenario.modes {
        let outcome = play(runner, scenario, *mode)?;
        let outcome = to_value(outcome).map_err(|source| Error::Format {
            path: Path::new(&scenario.name).to_owned(),
            source,
        })?;
        results.insert(Mode::name(*mode).to_owned(), normalize(&outcome));
    }
    Ok(results)
}

/// Shows the differences. `true` means that there is none.
fn report(
    title: &str,
    expected: &BTreeMap<String, Value>,
    actual: &BTreeMap<String, Value>,
) -> bool {
    let nothing = Value::Null;
    let modes = expected
        .keys()
        .chain(actual.keys())
        .collect::<std::collections::BTreeSet<_>>();
    let mut lines = Vec::new();
    for mode in modes {
        let (left, right) = (
            expected.get(mode).unwrap_or(&nothing),
            actual.get(mode).unwrap_or(&nothing),
        );
        lines.extend(
            differences(left, right)
                .iter()
                .map(|difference| format!("  {mode}{difference}")),
        );
    }
    if lines.is_empty() {
        return true;
    }
    say(title);
    for line in lines.iter().take(SHOWN) {
        say(line);
    }
    if lines.len() > SHOWN {
        say(&format!("  and {} more", lines.len() - SHOWN));
    }
    false
}

fn serve(store: &Store, name: &str) -> Result<bool> {
    let scenarios = store.scenarios(name)?;
    let Some(scenario) = scenarios.iter().find(|scenario| scenario.name == name) else {
        return Err(Error::Usage(format!("there is no scenario {name}")));
    };
    let server = ModelServer::start(Script::of(&scenario.scenario))?;
    say(&format!(
        "{}/v1  (POST {}/versus/turn/1 starts the next turn, Enter ends)",
        server.url(),
        server.url()
    ));
    drop(stdin().read_line(&mut String::new()));
    let (requests, problems) = server.finish();
    let requests = to_value(requests).map_err(|source| Error::Format {
        path: name.into(),
        source,
    })?;
    say(&format!("{requests:#}"));
    for problem in &problems {
        say(problem);
    }
    Ok(problems.is_empty())
}
