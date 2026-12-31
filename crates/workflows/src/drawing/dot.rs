//! The language of Graphviz.

use super::names::{Key, Kind, Names};
use super::plan::{Level, Line};
use crate::graph::sha256;

pub(super) fn write(level: &Level<'_>) -> String {
    let names = Names::new(level.keys(), wish);
    let mut writer = Writer {
        lines: Vec::new(),
        names: &names,
    };
    writer.lines.extend(
        [
            "digraph Workflow {",
            "  rankdir=TD;",
            "  node [shape=box, style=filled, fillcolor=lightblue];",
            "  edge [color=black, arrowhead=vee];",
            "",
        ]
        .map(str::to_owned),
    );
    writer.level(level, "  ");
    writer.lines.push("}".to_owned());
    writer.lines.join("\n")
}

fn wish(key: &Key) -> String {
    if key.kind == Kind::Box {
        // Graphviz draws a box only for a name that starts like this.
        let hash = sha256(&key.path.join("/"));
        return format!("cluster_{}", hash.get(..8).unwrap_or_default());
    }
    key.path.join("/")
}

struct Writer<'a> {
    lines: Vec<String>,
    names: &'a Names,
}

impl Writer<'_> {
    fn name(&self, key: &Key) -> String {
        quoted(self.names.get(key))
    }

    fn level(&mut self, level: &Level<'_>, indent: &str) {
        let executor = |id: &str| level.key(Kind::Executor, id);
        let start = level.graph.start_id();
        let name = self.name(&executor(start));
        let label = escaped(start);
        self.lines.push(format!(
            "{indent}{name} [fillcolor=lightgreen, label=\"{label}\\n(Start)\"];"
        ));
        for id in level.graph.executors().iter().map(crate::Executor::id) {
            if id != start {
                let name = self.name(&executor(id));
                self.lines
                    .push(format!("{indent}{name} [label={}];", quoted(id)));
            }
        }
        if !level.joins.is_empty() {
            self.lines.push(String::new());
        }
        for join in &level.joins {
            let name = self.name(&level.key(Kind::Join, &join.id));
            self.lines.push(format!(
                "{indent}{name} [shape=ellipse, fillcolor=lightgoldenrod, label=\"fan-in\"];"
            ));
        }
        for join in &level.joins {
            let name = self.name(&level.key(Kind::Join, &join.id));
            for source in &join.sources {
                let source = self.name(&executor(source));
                self.lines.push(format!("{indent}{source} -> {name};"));
            }
            let target = self.name(&executor(join.target));
            let label = join
                .label
                .map(|label| format!(" [label={}]", quoted(label)));
            let label = label.unwrap_or_default();
            self.lines
                .push(format!("{indent}{name} -> {target}{label};"));
        }
        for line in &level.lines {
            let (source, target) = (level.source(line), executor(line.target));
            let (source, target) = (self.name(&source), self.name(&target));
            let look = look(line);
            self.lines
                .push(format!("{indent}{source} -> {target}{look};"));
        }
        for inner in &level.inner {
            let Some(key) = inner.own_key() else { continue };
            let name = self.names.get(&key);
            let label = quoted(&format!("sub-workflow: {}", key.id()));
            let start = [
                format!("{indent}subgraph {name} {{"),
                format!("{indent}  label={label};"),
                format!("{indent}  style=dashed;"),
            ];
            self.lines.extend(start);
            self.level(inner, &format!("{indent}  "));
            self.lines.push(format!("{indent}}}"));
        }
    }
}

fn look(line: &Line<'_>) -> String {
    match (line.is_conditional, line.label) {
        (true, label) => {
            let label = quoted(label.unwrap_or("conditional"));
            format!(" [style=dashed, label={label}]")
        }
        (false, Some(label)) => format!(" [label={}]", quoted(label)),
        (false, None) => String::new(),
    }
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", escaped(text))
}

/// A backslash starts an order in a label, so it is doubled too.
fn escaped(text: &str) -> String {
    let text = text.replace('\\', "\\\\").replace('"', "\\\"");
    text.replace('\r', "").replace('\n', "\\n")
}
