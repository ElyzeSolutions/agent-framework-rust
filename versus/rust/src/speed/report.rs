//! The tables of the measurements, in Markdown.

use std::fmt::Write as _;
use std::process::Command;

use super::{Framework, Measured, Plan, growth, measure, plans};

/// Each framework does each work so often, in turns, and the one with the lowest processor time counts. Other work on the machine can
/// only make a measurement worse.
const TURNS: usize = 3;
/// How often a program starts for the middle value of the start.
const STARTS: usize = 9;

/// Measures all plans whose name has `filter`, with each program. `say` gets the name of each plan before it starts.
///
/// # Errors
///
/// A program fails.
pub fn table(
    programs: &[Framework],
    filter: &str,
    say: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let mut lines = machine();
    let mut head = vec!["Work".to_owned()];
    for value in ["Processor time", "Time", "First text", "Most memory"] {
        head.extend(
            programs
                .iter()
                .map(|program| format!("{value}, {}", program.name)),
        );
    }
    row(&mut lines, &head);
    rule(&mut lines, head.len());
    let (many, single): (Vec<Plan>, Vec<Plan>) =
        plans().into_iter().partition(|plan| plan.at_once > 1);
    for plan in single.iter().filter(|plan| plan.name.contains(filter)) {
        say(&plan.name);
        let ends = each(programs, plan)?;
        let mut cells = vec![plan.name.clone()];
        cells.extend(ends.iter().map(|end| milliseconds(end.cpu())));
        cells.extend(ends.iter().map(|end| milliseconds(end.time())));
        cells.extend(ends.iter().map(first_text));
        cells.extend(ends.iter().map(megabytes));
        row(&mut lines, &cells);
    }
    lines.push('\n');
    let mut head = vec!["Work".to_owned(), "Value".to_owned()];
    head.extend(programs.iter().map(|program| program.name.to_owned()));
    row(&mut lines, &head);
    rule(&mut lines, head.len());
    for plan in many.iter().filter(|plan| plan.name.contains(filter)) {
        say(&plan.name);
        let mut add = |value: &str, ends: &[Measured], show: fn(&Measured) -> String| {
            let mut cells = vec![plan.name.clone(), value.to_owned()];
            cells.extend(ends.iter().map(show));
            row(&mut lines, &cells);
        };
        // Python has one thread, so more of them say nothing about it.
        if plan.threads > 1 {
            let rust = programs.iter().filter(|program| program.name == "Rust");
            let ends = each(&rust.cloned().collect::<Vec<_>>(), plan)?;
            let mut cells = vec![
                plan.name.clone(),
                format!("runs in a second, {} threads", plan.threads),
            ];
            cells.extend(programs.iter().map(|program| {
                let end = ends.first().filter(|_| program.name == "Rust");
                end.map_or_else(|| "–".to_owned(), runs)
            }));
            row(&mut lines, &cells);
            continue;
        }
        let ends = each(programs, plan)?;
        add("runs in a second, 1 thread", &ends, runs);
        add("processor time of a run", &ends, |end| {
            milliseconds(end.cpu())
        });
        add("most memory", &ends, megabytes);
    }
    if "start".contains(filter) {
        say("start");
        let ends = programs
            .iter()
            .map(start)
            .collect::<Result<Vec<_>, String>>()?;
        let mut cells = vec![
            "a new process".to_owned(),
            "start and one answer".to_owned(),
        ];
        cells.extend(ends.iter().map(|end| milliseconds(end.whole_seconds)));
        row(&mut lines, &cells);
        let mut cells = vec!["a new process".to_owned(), "most memory".to_owned()];
        cells.extend(ends.iter().map(megabytes));
        row(&mut lines, &cells);
    }
    Ok(lines)
}

/// Shows how the processor time of one run grows with the length.
///
/// # Errors
///
/// A program fails.
pub fn growth_table(
    programs: &[Framework],
    filter: &str,
    say: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let mut lines = machine();
    for program in programs {
        writeln!(
            lines,
            "{}, processor time of a run. Each column has twice the length of the one before:\n",
            program.name
        )
        .map_err(|error| error.to_string())?;
        let mut first = true;
        for plans in growth() {
            let Some(name) = plans.first().map(|plan| plan.name.clone()) else {
                continue;
            };
            if !name.contains(filter) {
                continue;
            }
            if std::mem::take(&mut first) {
                let mut head = vec!["Work".to_owned()];
                head.extend((0..plans.len()).map(|step| format!("× {}", 1_u32 << step)));
                row(&mut lines, &head);
                rule(&mut lines, head.len());
            }
            say(&name);
            let mut cells = vec![name];
            for plan in &plans {
                cells.push(milliseconds(measure(program, plan)?.cpu()));
            }
            row(&mut lines, &cells);
        }
        lines.push('\n');
    }
    Ok(lines)
}

fn each(programs: &[Framework], plan: &Plan) -> Result<Vec<Measured>, String> {
    let mut ends: Vec<Measured> = Vec::new();
    for turn in 0..TURNS {
        for (place, program) in programs.iter().enumerate() {
            let end = measure(program, plan)?;
            match ends.get_mut(place) {
                Some(best) if end.cpu() < best.cpu() => *best = end,
                None if turn == 0 => ends.push(end),
                _ => {}
            }
        }
    }
    // The same work has the same number of requests. Another number would compare two different things.
    let mut requests = ends.iter().map(|end| end.requests);
    let expected = requests.next().unwrap_or_default();
    if requests.any(|other| (other - expected).abs() > 0.01) {
        return Err(format!("{}: the numbers of requests differ", plan.name));
    }
    Ok(ends)
}

/// The start with the middle time.
fn start(program: &Framework) -> Result<Measured, String> {
    let plan = plans()
        .into_iter()
        .find(|plan| plan.name == "one question")
        .map(|plan| Plan {
            warm_up: 0,
            most_runs: 1,
            ..plan
        });
    let plan = plan.ok_or("there is no plan for the start")?;
    let ends = (0..STARTS).map(|_| measure(program, &plan));
    let mut ends = ends.collect::<Result<Vec<_>, _>>()?;
    ends.sort_by(|one, other| one.whole_seconds.total_cmp(&other.whole_seconds));
    let middle = ends.get(STARTS / 2).copied();
    middle.ok_or_else(|| "no start".to_owned())
}

/// The machine and the versions, because the numbers belong to them.
fn machine() -> String {
    let name = processor().unwrap_or_else(|| "an unknown processor".to_owned());
    let system = std::env::consts::OS;
    let compiler = said("rustc", &["--version"]).unwrap_or_default();
    format!("{name}, {system}, {compiler}\n\n")
}

/// Linux has a file with the name, and macOS a program that says it.
fn processor() -> Option<String> {
    let Ok(file) = std::fs::read_to_string("/proc/cpuinfo") else {
        return said("sysctl", &["-n", "machdep.cpu.brand_string"]);
    };
    let name = file
        .lines()
        .find_map(|line| line.strip_prefix("model name"))?;
    Some(name.trim_start_matches([' ', '\t', ':']).to_owned())
}

/// What a program writes, when it writes something.
fn said(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program).args(arguments).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn row(lines: &mut String, cells: &[String]) {
    lines.push_str("| ");
    lines.push_str(&cells.join(" | "));
    lines.push_str(" |\n");
}

fn rule(lines: &mut String, cells: usize) {
    let mut line = vec!["---:".to_owned(); cells];
    if let Some(first) = line.first_mut() {
        "---".clone_into(first);
    }
    row(lines, &line);
}

fn milliseconds(seconds: f64) -> String {
    let milliseconds = seconds * 1_000.0;
    if milliseconds < 10.0 {
        format!("{milliseconds:.2} ms")
    } else {
        format!("{milliseconds:.0} ms")
    }
}

fn first_text(end: &Measured) -> String {
    // The server needs its time before the first text, and only a run with one request has all of it there.
    let first = end.used.first_text_seconds.filter(|_| end.requests < 1.5);
    first.map_or_else(
        || "–".to_owned(),
        |first| milliseconds((first - end.server_seconds).max(0.0)),
    )
}

fn megabytes(end: &Measured) -> String {
    let peak = end.used.peak_mb;
    peak.map_or_else(|| "–".to_owned(), |peak| format!("{peak:.0} MB"))
}

fn runs(end: &Measured) -> String {
    format!("{:.0}", end.runs_per_second())
}
