//! Gives each node a name that no other node has.

use std::collections::{HashMap, HashSet};

/// What has a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Kind {
    Executor,
    Join,
    Internal,
    Box,
}

/// One node or box.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Key {
    pub kind: Kind,
    /// The ids of the executors around it, then its own id.
    pub path: Vec<String>,
}

impl Key {
    pub(super) fn id(&self) -> &str {
        self.path.last().map_or("", String::as_str)
    }

    /// The id of the executor around it.
    pub(super) fn around(&self) -> Option<&str> {
        let place = self.path.len().checked_sub(2)?;
        self.path.get(place).map(String::as_str)
    }
}

/// The names of one drawing.
pub(super) struct Names(HashMap<Key, String>);

impl Names {
    /// Two nodes that want the same name get different ones. A node that wants its own id comes first, so it keeps it. The same
    /// workflow always gets the same names.
    pub(super) fn new(keys: Vec<Key>, wish: fn(&Key) -> String) -> Self {
        let mut wishes: Vec<(bool, Key, String)> = keys
            .into_iter()
            .map(|key| {
                let name = wish(&key);
                (name != key.id(), key, name)
            })
            .collect();
        wishes.sort_unstable();
        let wanted: HashSet<String> = wishes.iter().map(|(_, _, name)| name.clone()).collect();
        // The next number for each name, so that many equal names take no more time than different ones.
        let mut numbers: HashMap<String, usize> = HashMap::new();
        let mut used = HashSet::new();
        let mut names = HashMap::new();
        for (_, key, wish) in wishes {
            let mut name = wish.clone();
            while used.contains(&name) || (name != wish && wanted.contains(&name)) {
                let number = numbers.entry(wish.clone()).or_insert(1);
                *number += 1;
                name = format!("{wish}_{number}");
            }
            used.insert(name.clone());
            names.insert(key, name);
        }
        Self(names)
    }

    pub(super) fn get(&self, key: &Key) -> &str {
        self.0.get(key).map_or("", String::as_str)
    }
}
