//! The arguments of the command.

use std::collections::BTreeMap;
use std::env;
use std::path::PathBuf;

use crate::error::Error;

pub const HELP: &str = "\
Compares the tests of this workspace with the tests of Microsoft.

usage: parity <command> [options]

  fetch                  make shallow clones of Microsoft's projects in .cache/upstream
  catalog                write the lists of their tests in parity/catalog
    --check              change nothing, fail when a list is not up to date
  news                   compare the lists with the newest versions of Microsoft, in Markdown; fails when there is news
  check                  find mistakes in our tests, exclusions and answers
  report                 show how many tests are written and open, and which ignored tests ran by hand
    --results <file>     add the saved output of `cargo test --no-fail-fast`
    --list               show each test that needs work
    --json               write JSON
    --markdown           write a summary in Markdown
    --complete           fail while a test does not pass or `check` finds a problem, needs --results

  --source <name>=<dir>  for fetch and catalog: use this clone for a source of sources.toml
  --root <dir>           the folder with parity/sources.toml, if it is not above this one
";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Table,
    List,
    Json,
    Markdown,
}

pub enum Command {
    Help,
    Fetch,
    Catalog {
        check: bool,
    },
    News,
    Check,
    Report {
        results: Option<PathBuf>,
        format: Format,
        complete: bool,
    },
}

pub struct Arguments {
    pub command: Command,
    pub root: PathBuf,
    /// The clones that the caller has, by source name.
    pub clones: BTreeMap<String, PathBuf>,
}

pub fn parse(mut words: impl Iterator<Item = String>) -> Result<Arguments, Error> {
    let name = words.next().unwrap_or_else(|| "help".to_owned());
    let mut root = None;
    let mut clones = BTreeMap::new();
    let mut check = false;
    let mut results = None;
    let mut format = Format::Table;
    let mut complete = false;
    while let Some(option) = words.next() {
        let mut value = || {
            let message = format!("{option} needs a value");
            words.next().ok_or(Error::Usage(message))
        };
        match (name.as_str(), option.as_str()) {
            (_, "--root") => root = Some(PathBuf::from(value()?)),
            ("fetch" | "catalog", "--source") => {
                let value = value()?;
                let (source, folder) = value.split_once('=').ok_or_else(|| {
                    Error::Usage(format!("`{value}` has not the form <name>=<dir>"))
                })?;
                clones.insert(source.to_owned(), PathBuf::from(folder));
            }
            ("catalog", "--check") => check = true,
            ("report", "--results") => results = Some(PathBuf::from(value()?)),
            ("report", "--list") => format = Format::List,
            ("report", "--json") => format = Format::Json,
            ("report", "--markdown") => format = Format::Markdown,
            ("report", "--complete") => complete = true,
            _ => {
                let message = format!("`parity {name}` has no option `{option}`");
                return Err(Error::Usage(message));
            }
        }
    }
    if complete && results.is_none() {
        let message = "--complete needs --results, because only results prove that a test ran";
        return Err(Error::Usage(message.to_owned()));
    }
    let command = match name.as_str() {
        "help" | "--help" | "-h" => Command::Help,
        "fetch" => Command::Fetch,
        "catalog" => Command::Catalog { check },
        "news" => Command::News,
        "check" => Command::Check,
        "report" => Command::Report {
            results,
            format,
            complete,
        },
        _ => return Err(Error::Usage(format!("there is no command `{name}`"))),
    };
    let root = match (root, &command) {
        (Some(root), _) => root,
        (None, Command::Help) => PathBuf::new(),
        (None, _) => find_root()?,
    };
    Ok(Arguments {
        command,
        root,
        clones,
    })
}

fn find_root() -> Result<PathBuf, Error> {
    let current = env::current_dir()?;
    let mut above = current.ancestors();
    let root = above.find(|folder| folder.join("parity/sources.toml").is_file());
    let message = || Error::Usage("no parity/sources.toml here or above, use --root".to_owned());
    root.map(PathBuf::from).ok_or_else(message)
}
