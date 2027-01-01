//! How Claude Code starts.

use std::path::{Path, PathBuf};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_program::ProgramCommand;
use serde_json::{Value, json};

use crate::variables::variables;
use crate::{ClaudeOptions, Skills, SystemPrompt, TOOLS_SERVER, Thinking};

/// What the agent adds to the options for one start.
#[derive(Default)]
pub(crate) struct Start<'a> {
    /// The conversation that goes on.
    pub(crate) resume: Option<&'a str>,
    /// The tools of the framework, with the names that Claude Code gives them.
    pub(crate) tools: Vec<String>,
    /// Somebody answers the questions of Claude Code.
    pub(crate) answers_questions: bool,
}

pub(crate) fn command(options: &ClaudeOptions, start: &Start<'_>) -> Result<ProgramCommand> {
    let program = options.cli_path.clone().map_or_else(find, Ok)?;
    if program
        .extension()
        .is_some_and(|end| end.eq_ignore_ascii_case("cmd") || end.eq_ignore_ascii_case("bat"))
    {
        // The shell of Windows would read the arguments a second time.
        return Err(invalid(
            "`cli_path` cannot be a batch file. Use the program itself.",
        ));
    }
    let mut command = ProgramCommand::new(program);
    command.arguments = arguments(options, start)?;
    command.environment = variables(options);
    command.folder.clone_from(&options.cwd);
    Ok(command)
}

/// Where the ways to install Claude Code put it, below the home folder.
const HOME_FOLDERS: [&str; 5] = [
    ".npm-global/bin",
    ".local/bin",
    "node_modules/.bin",
    ".yarn/bin",
    ".claude/local",
];

fn find() -> Result<PathBuf> {
    agent_framework_program::find("claude", &HOME_FOLDERS).ok_or_else(|| {
        let text = "Claude Code not found. Install it, for example with `npm install -g @anthropic-ai/claude-code`, or give its place in `cli_path`.";
        Error::new(ErrorKind::Agent, text)
    })
}

/// A value goes after `=`, so that a value with a `-` at its start is never an option.
fn arguments(options: &ClaudeOptions, start: &Start<'_>) -> Result<Vec<String>> {
    let mut all = Arguments(Vec::new());
    all.two("--output-format", "stream-json");
    all.flag("--verbose", true);
    all.0.extend(system_prompt(options.system_prompt.as_ref()));
    all.value(
        "--tools",
        options.built_in_tools.as_ref().map(|names| names.join(",")),
    );

    let (allowed, sources) = with_skills(options)?;
    all.list(
        "--allowedTools",
        allowed.into_iter().chain(start.tools.iter().cloned()),
    );
    all.value("--max-turns", options.max_turns.filter(|turns| *turns > 0));
    all.value("--max-budget-usd", options.max_budget_usd);
    all.list("--disallowedTools", options.disallowed_tools.clone());
    all.value("--task-budget", options.task_budget);
    all.value("--model", options.model.as_ref());
    all.value("--fallback-model", options.fallback_model.as_ref());
    all.list("--betas", options.betas.clone());
    all.value(
        "--permission-prompt-tool",
        start.answers_questions.then_some("stdio"),
    );
    all.value("--permission-mode", options.permission_mode.as_ref());
    all.value("--resume", start.resume);
    if let Some(mut settings) = options.settings_value()? {
        if settings.starts_with('-') {
            settings.insert_str(0, "./");
        }
        all.two("--settings", &settings);
    }
    for folder in &options.add_dirs {
        all.value("--add-dir", Some(path(folder)?));
    }
    if let Some(servers) = servers(options, !start.tools.is_empty())? {
        all.two(
            "--mcp-config",
            &json!({ "mcpServers": servers }).to_string(),
        );
    }
    all.flag("--include-partial-messages", true);
    all.flag("--include-hook-events", options.include_hook_events);
    all.flag("--strict-mcp-config", options.strict_mcp_config);
    all.flag(
        "--fork-session",
        options.fork_session && start.resume.is_some(),
    );
    all.value("--setting-sources", sources.map(|names| names.join(",")));
    for folder in &options.plugins {
        all.value("--plugin-dir", Some(path(folder)?));
    }
    match options.thinking {
        None => {}
        Some(Thinking::Adaptive) => all.value("--thinking", Some("adaptive")),
        Some(Thinking::Disabled) => all.value("--thinking", Some("disabled")),
        Some(Thinking::Budget(tokens)) => all.value("--max-thinking-tokens", Some(tokens)),
    }
    all.value("--effort", options.effort.as_ref());
    all.value("--json-schema", options.output_schema.as_ref());
    all.two("--input-format", "stream-json");
    Ok(all.0)
}

struct Arguments(Vec<String>);

impl Arguments {
    fn flag(&mut self, name: &str, is_on: bool) {
        if is_on {
            self.0.push(name.to_owned());
        }
    }

    fn two(&mut self, name: &str, value: &str) {
        self.0.extend([name.to_owned(), value.to_owned()]);
    }

    fn value(&mut self, name: &str, value: Option<impl ToString>) {
        let value = value.map(|value| format!("{name}={}", value.to_string()));
        self.0.extend(value);
    }

    fn list(&mut self, name: &str, values: impl IntoIterator<Item = String>) {
        let values: Vec<_> = values.into_iter().collect();
        self.value(name, (!values.is_empty()).then(|| values.join(",")));
    }
}

fn system_prompt(prompt: Option<&SystemPrompt>) -> Option<String> {
    Some(match prompt {
        None => "--system-prompt=".to_owned(),
        Some(SystemPrompt::Text(text)) => format!("--system-prompt={text}"),
        Some(SystemPrompt::File(file)) => format!("--system-prompt-file={}", file.display()),
        Some(SystemPrompt::Preset { append, .. }) => {
            format!("--append-system-prompt={}", append.as_ref()?)
        }
    })
}

/// The allowed tools and the places of settings. Skills need both. The settings of the folder can start programs, so without a word of
/// the program only the ones of the user count.
fn with_skills(options: &ClaudeOptions) -> Result<(Vec<String>, Option<Vec<String>>)> {
    let mut allowed = options.allowed_tools.clone();
    let sources = |usual: &[&str]| {
        let usual = || usual.iter().map(|&name| name.to_owned()).collect();
        Some(options.setting_sources.clone().unwrap_or_else(usual))
    };
    let rules = match &options.skills {
        None => return Ok((allowed, sources(&["user"]))),
        Some(Skills::All) => vec!["Skill".to_owned()],
        Some(Skills::Named(names)) => {
            let rules = names.iter().map(|name| skill_rule(name));
            rules.collect::<Result<_>>()?
        }
    };
    for rule in rules {
        if !allowed.contains(&rule) {
            allowed.push(rule);
        }
    }
    Ok((allowed, sources(&["user", "project"])))
}

/// Claude Code cuts the list of rules at commas, and it knows no way to write one in a name.
fn skill_rule(name: &str) -> Result<String> {
    let is_bad =
        |letter: char| matches!(letter, '(' | ')' | ',' | '\u{feff}') || letter.is_control();
    if name.trim().is_empty() || name.trim() != name || name == "*" || name.contains(is_bad) {
        let text = format!(
            "Invalid skill name {name:?}. Use the name of the folder of the skill, or `Skills::All`."
        );
        return Err(invalid(text));
    }
    Ok(format!("Skill({name})"))
}

fn servers(options: &ClaudeOptions, has_tools: bool) -> Result<Option<JsonMap>> {
    let mut servers = options.mcp_servers.clone();
    if servers.contains_key(TOOLS_SERVER) {
        let text = format!("The name '{TOOLS_SERVER}' of an MCP server belongs to the agent.");
        return Err(invalid(text));
    }
    if has_tools {
        let own: Value = json!({ "type": "sdk", "name": TOOLS_SERVER });
        servers.insert(TOOLS_SERVER.to_owned(), own);
    }
    Ok((!servers.is_empty()).then_some(servers))
}

fn path(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| invalid("The path of a folder must be Unicode."))
}

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
