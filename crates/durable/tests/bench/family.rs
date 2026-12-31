//! A run with its inner runs. The scheduler starts an inner run at once and tells the outer one when it ends. A test says when each
//! other step is done.

use std::collections::BTreeMap;

use agent_framework_durable::WorkflowClient;
use agent_framework_durable::durabletask::wire::history_event::EventType;
use serde_json::{Value, json};

use super::{Bench, Board, End, Todo, Turn, child_ended};

/// The outermost run has the id `root`.
pub struct Family {
    pub bench: Bench,
    turns: BTreeMap<String, Turn>,
    todo: BTreeMap<String, Vec<Todo>>,
    /// The outer run and the action of each inner run.
    parents: BTreeMap<String, (String, i32)>,
}

impl Family {
    pub async fn start(mut bench: Bench, workflow: &str) -> Self {
        let turn = bench.start(workflow, "root", json!("go")).await;
        let mut family = Self {
            bench,
            turns: BTreeMap::new(),
            todo: BTreeMap::new(),
            parents: BTreeMap::new(),
        };
        family.take("root", turn).await;
        family
    }

    async fn take(&mut self, instance: &str, turn: Turn) {
        let mut turns = vec![(instance.to_owned(), turn)];
        while let Some((instance, turn)) = turns.pop() {
            self.bench.same_after_restart(&instance, &turn).await;
            for todo in &turn.todo {
                let Todo::Child {
                    id,
                    name,
                    instance: child,
                    input,
                } = todo
                else {
                    let open = self.todo.entry(instance.clone()).or_default();
                    open.push(todo.clone());
                    continue;
                };
                self.parents.insert(child.clone(), (instance.clone(), *id));
                let start = self.bench.start_as(name, child, Some(&instance), input);
                turns.push((child.clone(), start.await));
            }
            if matches!(turn.end, Some(End::Completed(_)))
                && let Some((parent, id)) = self.parents.get(&instance)
            {
                let event = child_ended(*id, &turn);
                turns.push((parent.clone(), self.bench.feed(parent, vec![event]).await));
            }
            self.turns.insert(instance, turn);
        }
    }

    /// The names of the steps that are not done.
    pub fn open(&self, instance: &str) -> Vec<&str> {
        let todo = self.todo.get(instance).into_iter().flatten();
        todo.map(Todo::name).collect()
    }

    /// Takes the open step of an executor out of the list.
    pub fn pick(&mut self, instance: &str, executor: &str) -> Todo {
        let open = self.todo.entry(instance.to_owned()).or_default();
        let end = format!("-{executor}");
        let place = open.iter().position(|todo| todo.name().ends_with(&end));
        open.remove(place.unwrap_or_else(|| panic!("no step of {executor}: {open:?}")))
    }

    /// Does the open step of an executor.
    pub async fn complete(&mut self, instance: &str, executor: &str) {
        let todo = self.pick(instance, executor);
        let result = self.bench.perform(instance, &todo).await;
        self.feed(instance, result).await;
    }

    pub async fn feed(&mut self, instance: &str, event: EventType) {
        let turn = self.bench.feed(instance, vec![event]).await;
        self.take(instance, turn).await;
    }

    /// The action of the outer run that started an inner one.
    pub fn action_of(&self, child: &str) -> i32 {
        self.parents[child].1
    }

    pub fn turn(&self, instance: &str) -> &Turn {
        &self.turns[instance]
    }

    pub fn root(&self) -> &Turn {
        self.turn("root")
    }

    /// The inner runs that the status of the outermost one shows.
    pub fn shown(&self) -> &Value {
        &self.root().status["subworkflows"]
    }

    fn client(&self) -> (WorkflowClient, Board) {
        let board = Board::family(self.turns.iter().map(|(id, turn)| {
            let parent = self.parents.get(id).map(|(parent, _)| parent.clone());
            (id.clone(), parent, turn.status.clone())
        }));
        (WorkflowClient::new(board.clone(), "orders").unwrap(), board)
    }

    /// The requests that a client sees, in the order of their names.
    pub async fn pending(&self) -> Vec<String> {
        let requests = self.client().0.requests("root").await.unwrap();
        let mut ids: Vec<String> = requests.into_iter().map(|one| one.request_id).collect();
        ids.sort();
        ids
    }

    /// Sends an answer with a client of the outermost run. `false`: the client refused it.
    pub async fn reply(&mut self, request: &str, answer: Value) -> bool {
        let (client, board) = self.client();
        let is_sent = client.answer("root", request, answer).await.is_ok();
        assert_eq!(board.raised().len(), usize::from(is_sent));
        for (instance, name, data) in board.raised() {
            self.feed(&instance, super::raised(&name, &data)).await;
        }
        is_sent
    }
}
