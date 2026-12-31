//! The language of Mermaid.

use super::names::{Key, Kind, Names};
use super::plan::Level;

/// Words of the language. A node with such a name breaks the drawing.
const WORDS: [&str; 14] = [
    "end",
    "subgraph",
    "graph",
    "flowchart",
    "direction",
    "style",
    "linkStyle",
    "classDef",
    "class",
    "click",
    "href",
    "call",
    "default",
    "interpolate",
];

pub(super) fn write(level: &Level<'_>) -> String {
    let mut keys = level.keys();
    // The box of the first level has the name of its executor, so the arrows go to the box.
    keys.retain(|key| key.kind != Kind::Box || key.path.len() > 1);
    let names = Names::new(keys, wish);
    let mut writer = Writer {
        lines: vec!["flowchart TD".to_owned()],
        names: &names,
    };
    writer.level(level, "  ");
    writer.lines.join("\n")
}

/// The id as far as Mermaid allows it. An executor in an inner workflow has the id of the executor around it in front.
fn wish(key: &Key) -> String {
    let around = key.around().map(|id| format!("{}__", safe(id)));
    let around = around.unwrap_or_default();
    match key.kind {
        Kind::Executor | Kind::Internal => not_a_word(format!("{around}{}", safe(key.id()))),
        Kind::Box => not_a_word(safe(key.id())),
        Kind::Join => {
            // `fan_in::target::digest`
            let id = key.id();
            let id = id.strip_prefix("fan_in::").unwrap_or(id);
            let (target, digest) = id.rsplit_once("::").unwrap_or((id, ""));
            format!("fan_in__{around}{}", safe(&format!("{target}__{digest}")))
        }
    }
}

fn not_a_word(name: String) -> String {
    if WORDS.contains(&name.as_str()) {
        return format!("{name}_");
    }
    name
}

/// Mermaid takes letters, digits and `_`. The first one must be a letter.
fn safe(id: &str) -> String {
    let id: String = id
        .chars()
        .map(|one| {
            if one.is_ascii_alphanumeric() {
                one
            } else {
                '_'
            }
        })
        .collect();
    if id.starts_with(|first: char| first.is_ascii_alphabetic()) {
        id
    } else {
        format!("n_{id}")
    }
}

struct Writer<'a> {
    lines: Vec<String>,
    names: &'a Names,
}

impl Writer<'_> {
    fn level(&mut self, level: &Level<'_>, indent: &str) {
        let names = self.names;
        let executor = |id: &str| names.get(&level.key(Kind::Executor, id));
        let start = level.graph.start_id();
        self.lines.push(format!(
            "{indent}{}[\"{} (Start)\"];",
            executor(start),
            escaped(start)
        ));
        for id in level.graph.executors().iter().map(crate::Executor::id) {
            if id != start {
                self.lines
                    .push(format!("{indent}{}[\"{}\"];", executor(id), escaped(id)));
            }
        }
        for join in &level.joins {
            let name = names.get(&level.key(Kind::Join, &join.id));
            self.lines.push(format!("{indent}{name}((fan-in))"));
        }
        for join in &level.joins {
            let name = names.get(&level.key(Kind::Join, &join.id));
            for source in &join.sources {
                self.lines
                    .push(format!("{indent}{} --> {name};", executor(source)));
            }
            self.arrow(indent, name, executor(join.target), join.label);
        }
        for line in &level.lines {
            let source = names.get(&level.source(line));
            let target = executor(line.target);
            if line.is_conditional {
                let label = line.label.map_or("conditional".to_owned(), arrow_text);
                self.lines
                    .push(format!("{indent}{source} -. {label} .-> {target};"));
            } else {
                self.arrow(indent, source, target, line.label);
            }
        }
        for inner in &level.inner {
            let Some(key) = inner.own_key() else { continue };
            let name = if level.path.is_empty() {
                executor(key.id())
            } else {
                names.get(&key)
            };
            self.lines.push(format!("{indent}subgraph {name}"));
            self.level(inner, &format!("{indent}  "));
            self.lines.push(format!("{indent}end"));
        }
    }

    fn arrow(&mut self, indent: &str, source: &str, target: &str, label: Option<&str>) {
        let label = label.map(|label| format!("|{}|", arrow_text(label)));
        let label = label.unwrap_or_default();
        self.lines
            .push(format!("{indent}{source} -->{label} {target};"));
    }
}

/// A text in quotes.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for one in text.chars() {
        match one {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("<br/>"),
            '\r' => {}
            one => out.push(one),
        }
    }
    out
}

/// A text at an arrow has no quotes, so more characters could end it.
fn arrow_text(text: &str) -> String {
    let mut out = escaped(text);
    for (one, code) in [
        ('|', "&#124;"),
        ('(', "&#40;"),
        (')', "&#41;"),
        ('[', "&#91;"),
        (']', "&#93;"),
        ('{', "&#123;"),
        ('}', "&#125;"),
    ] {
        out = out.replace(one, code);
    }
    out
}
