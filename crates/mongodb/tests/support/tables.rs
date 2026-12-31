//! The collections of the fake server and its commands.

use std::collections::BTreeMap;

use mongodb::bson::{Bson, Document, doc};

use super::order::{equal, number};
use super::{query, stages};

#[derive(Debug, Default, Clone)]
pub struct Table {
    pub documents: Vec<Document>,
    /// The normal indexes.
    pub indexes: Vec<Document>,
    /// The indexes for search.
    pub searches: Vec<Document>,
    /// So many times a new index for search says that it is not ready.
    pub building: usize,
}

impl Table {
    pub fn search_indexes(&self, name: Option<&str>) -> Vec<Document> {
        let mut indexes = self.searches.clone();
        indexes.retain(|index| name.is_none() || index.get_str("name").ok() == name);
        indexes
    }

    fn replace(&mut self, document: Document) {
        let id = document.get("_id").expect("a document needs a key").clone();
        let mut known = self.documents.iter_mut();
        match known.find(|known| equal(known.get("_id").unwrap(), &id)) {
            Some(known) => *known = document,
            None => self.documents.push(document),
        }
    }
}

/// All collections. The real server also has databases; one is enough here.
#[derive(Debug, Default)]
pub struct Tables {
    pub all: BTreeMap<String, Table>,
    /// The most documents in one answer.
    pub page: Option<usize>,
    cursors: BTreeMap<i64, Vec<Document>>,
}

/// The answer to a command that failed.
pub fn refusal(code: i32, name: &str, text: &str) -> Document {
    doc! { "ok": 0, "code": code, "codeName": name, "errmsg": text }
}

fn wrong(text: impl Into<String>) -> Document {
    refusal(2, "BadValue", &text.into())
}

fn documents(command: &Document, name: &str) -> Vec<Document> {
    let items = command.get_array(name).unwrap().iter();
    items.map(|it| it.as_document().unwrap().clone()).collect()
}

impl Tables {
    pub fn run(&mut self, command: &Document) -> Document {
        let (name, table) = command.iter().next().expect("a command has a name");
        let table = table.as_str().unwrap_or_default().to_owned();
        match name.as_str() {
            "ping" | "endSessions" | "killCursors" => doc! { "ok": 1 },
            "listCollections" => self.list(command),
            "create" => {
                if self.all.contains_key(&table) {
                    return refusal(48, "NamespaceExists", "the collection is there");
                }
                self.all.insert(table, Table::default());
                doc! { "ok": 1 }
            }
            "drop" => match self.all.remove(&table) {
                Some(_) => doc! { "ok": 1 },
                None => refusal(26, "NamespaceNotFound", "ns not found"),
            },
            "getMore" => self.more(command),
            // The server makes a collection when somebody writes into it.
            "update" => self.update(self.table(&table), command, table),
            "find" => self.find(command, &table),
            "delete" => {
                let mut known = self.table(&table);
                for delete in documents(command, "deletes") {
                    let filter = delete.get_document("q").unwrap();
                    known
                        .documents
                        .retain(|document| !query::fits(filter, document).unwrap());
                }
                self.put(&table, known);
                doc! { "ok": 1, "n": 0 }
            }
            "aggregate" => {
                let mut known = self.table(&table);
                let stages = command.get_array("pipeline").unwrap();
                let found = stages::run(&mut known, stages);
                if known.building > 0 {
                    known.building -= 1;
                } else {
                    for index in &mut known.searches {
                        index.insert("queryable", index.get_str("status").ok() != Some("FAILED"));
                    }
                }
                self.put(&table, known);
                match found {
                    Ok(found) => self.cursor(found, &table),
                    Err(text) => wrong(text),
                }
            }
            "createSearchIndexes" => self.create_searches(command, &table),
            "createIndexes" => {
                let mut known = self.table(&table);
                known.indexes.extend(documents(command, "indexes"));
                self.put(&table, known);
                doc! { "ok": 1 }
            }
            "listIndexes" => match self.all.get(&table) {
                Some(known) => {
                    let mut indexes = vec![doc! { "v": 2, "name": "_id_", "key": { "_id": 1 } }];
                    indexes.extend(known.indexes.clone());
                    self.cursor(indexes, &table)
                }
                None => refusal(26, "NamespaceNotFound", "ns does not exist"),
            },
            other => refusal(59, "CommandNotFound", other),
        }
    }

    fn table(&self, name: &str) -> Table {
        self.all.get(name).cloned().unwrap_or_default()
    }

    fn put(&mut self, name: &str, table: Table) {
        if let Some(known) = self.all.get_mut(name) {
            *known = table;
        }
    }

    fn list(&mut self, command: &Document) -> Document {
        let filter = command.get_document("filter").cloned().unwrap_or_default();
        let names = self.all.keys();
        let names = names.map(|name| doc! { "name": name, "type": "collection" });
        let names = names.filter(|row| query::fits(&filter, row).unwrap());
        let names = names.collect();
        self.cursor(names, "$cmd.listCollections")
    }

    fn update(&mut self, mut known: Table, command: &Document, table: String) -> Document {
        let mut count = 0;
        for update in documents(command, "updates") {
            let document = update.get_document("u").unwrap().clone();
            let id = doc! { "_id": document.get("_id").unwrap() };
            assert_eq!(*update.get_document("q").unwrap(), id);
            assert!(update.get_bool("upsert").unwrap());
            known.replace(document);
            count += 1;
        }
        self.all.insert(table, known);
        doc! { "ok": 1, "n": count }
    }

    fn find(&mut self, command: &Document, table: &str) -> Document {
        let known = self.table(table);
        let part = |name: &str| command.get_document(name).cloned().unwrap_or_default();
        let filter = part("filter");
        let mut found = Vec::new();
        for document in &known.documents {
            match query::fits(&filter, document) {
                Ok(true) => found.push(document.clone()),
                Ok(false) => {}
                Err(text) => return wrong(text),
            }
        }
        query::sort(&mut found, &part("sort"));
        let size = |name: &str| command.get(name).and_then(number).map(|size| size as usize);
        let found = found.into_iter().skip(size("skip").unwrap_or(0));
        let limit = size("limit").filter(|limit| *limit > 0);
        let found = found.take(limit.unwrap_or(usize::MAX));
        let projection = part("projection");
        let found = found.map(|document| query::project(&document, &projection, None));
        let found = found.collect();
        self.cursor(found, table)
    }

    fn create_searches(&mut self, command: &Document, table: &str) -> Document {
        let mut known = self.table(table);
        for model in documents(command, "indexes") {
            let name = model.get_str("name").unwrap();
            if !known.search_indexes(Some(name)).is_empty() {
                return refusal(68, "IndexAlreadyExists", "the index is there");
            }
            known.searches.push(doc! {
                "id": "1",
                "name": name,
                "type": model.get_str("type").unwrap(),
                "status": "READY",
                "queryable": known.building == 0,
                "latestDefinition": model.get_document("definition").unwrap().clone(),
            });
        }
        self.put(table, known);
        doc! { "ok": 1, "indexesCreated": [{ "id": "1", "name": "x" }] }
    }

    fn cursor(&mut self, mut found: Vec<Document>, table: &str) -> Document {
        let mut id = 0;
        if let Some(page) = self.page
            && found.len() > page
        {
            let rest = found.split_off(page);
            id = self.cursors.len() as i64 + 1;
            self.cursors.insert(id, rest);
        }
        doc! { "ok": 1, "cursor": { "id": id, "ns": format!("db.{table}"), "firstBatch": found } }
    }

    fn more(&mut self, command: &Document) -> Document {
        let id = command.get_i64("getMore").unwrap();
        let Some(mut found) = self.cursors.remove(&id) else {
            return refusal(43, "CursorNotFound", "the cursor is gone");
        };
        let page = self.page.unwrap_or(usize::MAX);
        let mut next = 0;
        if found.len() > page {
            self.cursors.insert(id, found.split_off(page));
            next = id;
        }
        let found = Bson::from(found);
        doc! { "ok": 1, "cursor": { "id": next, "ns": "db.items", "nextBatch": found } }
    }
}
