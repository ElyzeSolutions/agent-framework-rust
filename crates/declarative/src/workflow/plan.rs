//! Makes the graph of a workflow from its actions.

mod graph;
mod ids;

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_workflows::{Executor, Workflow, WorkflowBuilder};

use self::graph::Graph;
use self::ids::Ids;
use super::check::{id_of, kind_of, target_of};
use super::definition::{branches, failure};
use super::entry::{ENTRY, entry};
use super::node::{Call, Names, Quick, Shared, node};
use super::services::Services;
use super::step::{Step, When};
use crate::action::{self, Conditions, Fields, Loop, Next, Start};
use crate::value::{Record, Value};

/// A way out of a part of the graph.
#[derive(Clone)]
struct Exit {
    node: String,
    when: When,
}

/// One action, or a list of them, in the graph.
struct Part {
    /// The node that starts it.
    entry: String,
    /// What leads to the next action. Nothing after an end or a jump.
    exits: Vec<Exit>,
}

/// What an action knows about the actions around it.
#[derive(Clone, Copy, Default)]
struct Around<'a> {
    /// The start of the ids of new nodes in a branch.
    parent: Option<&'a str>,
    /// The node that starts the next round of the loop.
    next: Option<&'a str>,
}

/// Makes the nodes and edges of a workflow.
struct Planner<'a> {
    shared: &'a Shared,
    services: &'a Services,
    graph: Graph,
    ids: Ids<'a>,
    /// Ids of actions that are more than one node, with their first node.
    starts: HashMap<&'a str, String>,
    /// The nodes that jump, with the id of the target.
    jumps: Vec<(String, &'a str)>,
}

/// Makes the graph. `settle` adds the name and the settings of the workflow.
///
/// # Errors
///
/// A mistake in an action, or no action that this version knows.
pub(super) fn plan(
    actions: &[Value],
    shared: &Shared,
    services: &Services,
    settle: impl FnOnce(WorkflowBuilder) -> WorkflowBuilder,
) -> Result<Workflow> {
    let mut planner = Planner {
        shared,
        services,
        graph: Graph::default(),
        ids: Ids::new(actions),
        starts: HashMap::new(),
        jumps: Vec::new(),
    };
    let first = entry(shared)?;
    planner.graph.add(first);
    let all = planner.list(actions, Around::default())?;
    let all = all.ok_or_else(|| failure("Failed to create any executors from actions."))?;
    planner.graph.connect(ENTRY, &all.entry, When::Always);
    planner.jump()?;
    planner.graph.build(ENTRY, settle)
}

impl<'a> Planner<'a> {
    /// Actions one after the other. Nothing: none of them makes a node.
    fn list(&mut self, actions: &'a [Value], around: Around<'_>) -> Result<Option<Part>> {
        let mut whole: Option<Part> = None;
        for action in actions.iter().filter_map(Value::as_record) {
            let Some(part) = self.action(action, around)? else {
                continue;
            };
            whole = Some(match whole {
                None => part,
                Some(before) => {
                    self.lead(before.exits, &part.entry);
                    Part {
                        entry: before.entry,
                        exits: part.exits,
                    }
                }
            });
        }
        Ok(whole)
    }

    fn lead(&mut self, exits: Vec<Exit>, target: &str) {
        for exit in exits {
            self.graph.connect(&exit.node, target, exit.when);
        }
    }

    fn action(&mut self, action: &'a Record, around: Around<'_>) -> Result<Option<Part>> {
        let kind = kind_of(action);
        if action.get("disabled") == Some(&Value::Boolean(true)) {
            // It keeps its place, so a jump to it goes on with the next action.
            let id = self.pass_for(action, kind, |index| format!("{kind}_{index}"), Step::Done)?;
            return Ok(Some(Part {
                exits: always(&id),
                entry: id,
            }));
        }
        match kind {
            "If" | "ConditionGroup" => return self.condition(action, kind, around).map(Some),
            "Foreach" => return self.repeat(action, around).map(Some),
            "GotoAction" => return self.goto(action),
            "BreakLoop" => return self.leave(action, "Break", Step::Break, around).map(Some),
            "ContinueLoop" => {
                let step = Step::Continue;
                return self.leave(action, "Continue", step, around).map(Some);
            }
            _ => {}
        }
        if action::known_kind(kind).is_none() {
            // Safe in a log: `id_of` and `kinds` give names of the definition and of this crate.
            tracing::warn!(
                kind,
                action = id_of(action),
                "This kind of action is unknown and has no effect. The known ones are {}",
                action::kinds()
            );
            return Ok(None);
        }
        let index = self.ids.next();
        let id = match (id_of(action), around.parent) {
            (Some(id), _) => id.to_owned(),
            (None, Some(parent)) => self.ids.free(&format!("{parent}_{kind}_{index}")),
            (None, None) => self.ids.free(&format!("{kind}_{index}")),
        };
        let fields = Fields {
            id: &id,
            kind,
            record: action,
            limits: self.services.formulas,
        };
        self.graph
            .add(action::make(fields, self.shared, self.services)?);
        let is_end = action::is_end(kind);
        Ok(Some(Part {
            exits: if is_end { Vec::new() } else { always(&id) },
            entry: id,
        }))
    }

    /// The id of an action that is more than one node.
    fn structure(&mut self, action: &'a Record, kind: &str) -> String {
        let index = self.ids.next();
        id_of(action).map_or_else(|| format!("{kind}_{index}"), str::to_owned)
    }

    /// Adds a node with a new id.
    fn add(
        &mut self,
        wanted: &str,
        kind: &str,
        run: impl Fn(&mut Call) -> Result<Option<Step>> + Send + Sync + 'static,
    ) -> Result<String> {
        let id = self.ids.free(wanted);
        let names = Names { id: &id, kind };
        self.graph.add(node(names, self.shared, Quick(run))?);
        Ok(id)
    }

    fn condition(&mut self, action: &'a Record, kind: &str, around: Around<'_>) -> Result<Part> {
        let id = self.structure(action, kind);
        let fields = Fields {
            id: &id,
            kind,
            record: action,
            limits: self.services.formulas,
        };
        let is_if = kind == "If";
        let conditions = if is_if {
            Conditions::of_if(fields)
        } else {
            let cases = action.get("conditions").and_then(Value::as_table);
            Conditions::of_group(fields, cases.unwrap_or_default())?
        };
        let start = format!("{id}_eval");
        let start = self.add(&start, kind, move |call| conditions.run(call))?;
        self.note(action, &start);
        let mut lists = branches(kind, action);
        let otherwise = lists.pop().unwrap_or_default();
        let mut exits = Vec::new();
        for (index, actions) in lists.into_iter().enumerate() {
            let parent = if is_if {
                id.clone()
            } else {
                format!("{id}_case{index}")
            };
            let when = When::branch(Some(index));
            exits.extend(self.branch(actions, &parent, around, &start, when)?);
        }
        let when = When::branch(None);
        if otherwise.is_empty() {
            let name = if is_if { "else_pass" } else { "default" };
            let pass = self.pass(&format!("{id}_{name}"), "Pass")?;
            self.graph.connect(&start, &pass, when);
            exits.extend(always(&pass));
        } else {
            let parent = if is_if {
                id.clone()
            } else {
                format!("{id}_else")
            };
            exits.extend(self.branch(otherwise, &parent, around, &start, when)?);
        }
        Ok(Part {
            entry: start,
            exits,
        })
    }

    /// One branch. A branch without a node leads from the condition to the next action.
    fn branch(
        &mut self,
        actions: &'a [Value],
        parent: &str,
        around: Around<'_>,
        start: &str,
        when: When,
    ) -> Result<Vec<Exit>> {
        let around = Around {
            parent: Some(parent),
            ..around
        };
        let Some(part) = self.list(actions, around)? else {
            let node = start.to_owned();
            return Ok(vec![Exit { node, when }]);
        };
        self.graph.connect(start, &part.entry, when);
        Ok(part.exits)
    }

    fn repeat(&mut self, action: &'a Record, around: Around<'_>) -> Result<Part> {
        let id = self.structure(action, "Foreach");
        let fields = Fields {
            id: &id,
            kind: "Foreach",
            record: action,
            limits: self.services.formulas,
        };
        let start = self.ids.free(&format!("{id}_init"));
        let the_loop = Loop::read(fields, &start)?;
        let names = Names {
            id: &start,
            kind: "Foreach",
        };
        let first = Start(Arc::clone(&the_loop));
        let last = Next(the_loop);
        let run = Quick(move |call: &mut Call| first.run(call));
        self.graph.add(node(names, self.shared, run)?);
        self.note(action, &start);
        let next = self.add(&format!("{id}_next"), "ForeachNext", move |call| {
            last.run(call)
        })?;
        let end = self.pass(&format!("{id}_exit"), "Pass")?;
        let actions = action.get("actions").and_then(Value::as_table);
        let around = Around {
            next: Some(&next),
            ..around
        };
        let body = self.list(actions.unwrap_or_default(), around)?;
        if let Some(body) = body {
            self.graph.connect(&start, &body.entry, When::HasNext(true));
            self.lead(body.exits, &next);
            self.graph.connect(&next, &body.entry, When::HasNext(true));
            self.graph.connect(&start, &end, When::HasNext(false));
        } else {
            // Without a body nothing happens for the items, so the loop is over at once.
            self.graph.connect(&start, &end, When::Always);
        }
        self.graph.connect(&next, &end, When::HasNext(false));
        Ok(Part {
            entry: start,
            exits: always(&end),
        })
    }

    fn goto(&mut self, action: &'a Record) -> Result<Option<Part>> {
        let Some(target) = target_of(action) else {
            tracing::warn!("A GotoAction without a target has no effect");
            return Ok(None);
        };
        let wanted = |index| format!("goto_{target}_{index}");
        let id = self.pass_for(action, "GotoAction", wanted, Step::Done)?;
        self.jumps.push((id.clone(), target));
        Ok(Some(Part {
            entry: id,
            exits: Vec::new(),
        }))
    }

    fn leave(
        &mut self,
        action: &'a Record,
        name: &str,
        step: Step,
        around: Around<'_>,
    ) -> Result<Part> {
        let Some(next) = around.next else {
            let text = format!("{name}Loop action can only be used inside a Foreach loop");
            return Err(failure(text));
        };
        let kind = kind_of(action);
        let id = self.pass_for(action, kind, |index| format!("{name}_{index}"), step)?;
        self.graph.connect(&id, next, When::Always);
        Ok(Part {
            entry: id,
            exits: Vec::new(),
        })
    }

    /// A node that only tells the next one a step, with the id of the action.
    fn pass_for(
        &mut self,
        action: &Record,
        kind: &str,
        wanted: impl Fn(usize) -> String,
        step: Step,
    ) -> Result<String> {
        let index = self.ids.next();
        let id = match id_of(action) {
            Some(id) => id.to_owned(),
            None => self.ids.free(&wanted(index)),
        };
        self.graph.add(tell(&id, kind, self.shared, step)?);
        Ok(id)
    }

    fn pass(&mut self, wanted: &str, kind: &str) -> Result<String> {
        let id = self.ids.free(wanted);
        self.graph.add(tell(&id, kind, self.shared, Step::Done)?);
        Ok(id)
    }

    /// Remembers where an action with an id starts, for a jump.
    fn note(&mut self, action: &'a Record, start: &str) {
        if let Some(id) = id_of(action) {
            self.starts.insert(id, start.to_owned());
        }
    }

    /// Connects the jumps, now that all targets are there.
    fn jump(&mut self) -> Result<()> {
        for (source, target) in std::mem::take(&mut self.jumps) {
            let start = self.starts.get(target).map_or(target, String::as_str);
            if !self.graph.has(start) {
                let known = self.graph.ids().map(|id| format!("'{id}'"));
                let known = known.collect::<Vec<_>>().join(", ");
                return Err(failure(format!(
                    "GotoAction target '{target}' not found. Available action IDs: [{known}]"
                )));
            }
            self.graph.connect(&source, start, When::Always);
        }
        Ok(())
    }
}

fn always(node: &str) -> Vec<Exit> {
    vec![Exit {
        node: node.to_owned(),
        when: When::Always,
    }]
}

fn tell(id: &str, kind: &str, shared: &Shared, step: Step) -> Result<Executor> {
    let action = Quick(move |_: &mut Call| Ok(Some(step)));
    node(Names { id, kind }, shared, action)
}
