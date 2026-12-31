//! Answers in files, for your own machine. The files are the ones of the server packages of Microsoft for Python.

use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_agent::files::{SystemMove, exclusively, replace_file};
use agent_framework_core::BoxFuture;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_foundry_hosting::{HostConfig, StoreError, StoreErrorKind, StoreResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::{
    ItemPage, ResponseOwner, ResponseStore, conversation_of, exists, id_of, missing, output_of,
    without_copies,
};
use crate::convert::text;

/// Stands for an item in the output of an answer.
const REFERENCE: &str = "$item_ref";

/// Answers in a folder. Two programs must not write into one folder at the same time.
#[derive(Clone)]
pub struct FileResponses(Arc<Path>);

impl fmt::Debug for FileResponses {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("FileResponses").field(&self.0).finish()
    }
}

/// The files of one user.
struct Files(PathBuf);

#[derive(Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    input_item_ids: Vec<String>,
    #[serde(default)]
    output_item_ids: Vec<String>,
    #[serde(default)]
    history_item_ids: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Conversation {
    #[serde(default)]
    response_ids: Vec<String>,
}

fn hash(text: &str) -> String {
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(text) {
        // A `String` takes each text.
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

/// An id as the name of a file. Some ids come from a caller or from a model, so an unusual one becomes its hash.
fn file_name(id: &str) -> String {
    let is_plain = |letter: u8| letter.is_ascii_alphanumeric() || letter == b'_' || letter == b'-';
    if (1..=128).contains(&id.len()) && id.bytes().all(is_plain) {
        id.to_owned()
    } else {
        format!("~{}", hash(id))
    }
}

fn failed(error: &io::Error) -> StoreError {
    let text = format!("A file with an answer cannot be used: {}", error.kind());
    StoreError::new(StoreErrorKind::Unavailable, text)
}

fn damaged(text: &str) -> StoreError {
    StoreError::new(StoreErrorKind::Unavailable, text)
}

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> StoreResult<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed(&error)),
    };
    // The text of the error can have a part of the answer.
    let value = serde_json::from_slice(&bytes);
    value
        .map(Some)
        .map_err(|_| damaged("A file with an answer has not the expected form."))
}

fn write(path: &Path, value: &impl Serialize) -> StoreResult<()> {
    let bytes = serde_json::to_vec_pretty(value);
    let bytes = bytes.map_err(|_| damaged("An answer has no JSON form."))?;
    let folder = path.parent().unwrap_or(path);
    fs::create_dir_all(folder)
        .and_then(|()| replace_file(path, &bytes, &SystemMove))
        .map_err(|error| failed(&error))
}

impl Files {
    fn path(&self, folder: &str, id: &str, end: &str) -> PathBuf {
        self.0.join(folder).join(format!("{}{end}", file_name(id)))
    }

    fn answer(&self, id: &str) -> PathBuf {
        self.path("responses", id, ".json")
    }

    fn index(&self, id: &str) -> PathBuf {
        self.path("responses", id, ".indexes.json")
    }

    fn mark(&self, id: &str) -> PathBuf {
        self.path("responses", id, ".deleted")
    }

    fn is_live(&self, id: &str) -> bool {
        self.answer(id).exists() && !self.mark(id).exists()
    }

    fn keep<'a>(&self, items: impl IntoIterator<Item = &'a JsonMap>) -> StoreResult<Vec<String>> {
        let mut ids = Vec::new();
        for item in items {
            let id = id_of(item);
            if !id.is_empty() {
                write(&self.path("items", id, ".json"), item)?;
                ids.push(id.to_owned());
            }
        }
        Ok(ids)
    }

    fn item(&self, id: &str) -> StoreResult<Option<JsonMap>> {
        read(&self.path("items", id, ".json"))
    }

    /// Writes the answer. Its items are in files of their own.
    fn write_answer(&self, id: &str, mut response: JsonMap) -> StoreResult<()> {
        if let Some(Value::Array(output)) = response.get_mut("output") {
            for item in output {
                let id = item.get("id").and_then(Value::as_str);
                if let Some(id) = id.filter(|id| !id.is_empty()) {
                    *item = json!({REFERENCE: id});
                }
            }
        }
        write(&self.answer(id), &response)
    }

    fn create(
        &self,
        response: JsonMap,
        input: &[JsonMap],
        history_item_ids: Vec<String>,
    ) -> StoreResult<()> {
        let id = id_of(&response).to_owned();
        // The id of a deleted answer is not free again, because its items can still be a part of other answers.
        if self.answer(&id).exists() || self.mark(&id).exists() {
            return Err(exists());
        }
        let conversation = conversation_of(&response).map(str::to_owned);
        let index = Index {
            input_item_ids: self.keep(input)?,
            output_item_ids: self.keep(output_of(&response))?,
            history_item_ids,
        };
        write(&self.index(&id), &index)?;
        self.write_answer(&id, response)?;
        if let Some(conversation) = conversation {
            let path = self.path("conversations", &conversation, ".json");
            let mut saved: Conversation = read(&path)?.unwrap_or_default();
            if !saved.response_ids.contains(&id) {
                saved.response_ids.push(id);
                write(&path, &saved)?;
            }
        }
        Ok(())
    }

    fn get(&self, id: &str) -> StoreResult<Option<JsonMap>> {
        if self.mark(id).exists() {
            return Ok(None);
        }
        let Some(mut response) = read::<JsonMap>(&self.answer(id))? else {
            return Ok(None);
        };
        if let Some(Value::Array(output)) = response.get_mut("output") {
            for item in output {
                let fields = item.as_object().filter(|fields| fields.len() == 1);
                let Some(id) = fields.and_then(|fields| text(fields, REFERENCE)) else {
                    continue;
                };
                let saved = self.item(id)?;
                let saved =
                    saved.ok_or_else(|| damaged("An item of a saved answer is missing."))?;
                *item = Value::Object(saved);
            }
        }
        Ok(Some(response))
    }

    fn update(&self, response: JsonMap) -> StoreResult<()> {
        let id = id_of(&response).to_owned();
        if !self.is_live(&id) {
            return Err(missing());
        }
        let mut index: Index = read(&self.index(&id))?.unwrap_or_default();
        index.output_item_ids = self.keep(output_of(&response))?;
        self.write_answer(&id, response)?;
        write(&self.index(&id), &index)
    }

    fn delete(&self, id: &str) -> StoreResult<bool> {
        if !self.is_live(id) {
            return Ok(false);
        }
        fs::write(self.mark(id), "deleted").map_err(|error| failed(&error))?;
        // The answer is gone now. A name that stays in the list of its conversation is only slower to read.
        if let Err(error) = self.leave_conversation(id) {
            tracing::warn!(kind = ?error.kind(), "A deleted response stays in the list of its conversation");
        }
        Ok(true)
    }

    /// Takes an answer out of the list of its conversation.
    fn leave_conversation(&self, id: &str) -> StoreResult<()> {
        let answer: Option<JsonMap> = read(&self.answer(id))?;
        let Some(conversation) = answer.as_ref().and_then(conversation_of) else {
            return Ok(());
        };
        let path = self.path("conversations", conversation, ".json");
        let mut saved: Conversation = read(&path)?.unwrap_or_default();
        saved.response_ids.retain(|known| known != id);
        write(&path, &saved)
    }

    fn input_items(&self, id: &str, page: &ItemPage) -> StoreResult<Option<Vec<JsonMap>>> {
        if !self.is_live(id) {
            return Ok(None);
        }
        let index: Index = read(&self.index(id))?.unwrap_or_default();
        let mut ids = index.history_item_ids;
        ids.extend(index.input_item_ids);
        let items = page.of(ids);
        let items = items.iter().filter_map(|id| self.item(id).transpose());
        items.collect::<StoreResult<_>>().map(Some)
    }

    fn history(
        &self,
        previous: Option<String>,
        conversation: Option<&str>,
        limit: Option<usize>,
    ) -> StoreResult<Vec<String>> {
        let conversation: Conversation = match conversation {
            Some(id) => read(&self.path("conversations", id, ".json"))?.unwrap_or_default(),
            None => Conversation::default(),
        };
        let mut ids = Vec::new();
        for id in previous.into_iter().chain(conversation.response_ids) {
            if !self.is_live(&id) {
                continue;
            }
            let index: Index = read(&self.index(&id))?.unwrap_or_default();
            ids.extend(index.history_item_ids);
            ids.extend(index.input_item_ids);
            ids.extend(index.output_item_ids);
        }
        Ok(without_copies(ids, limit))
    }
}

impl FileResponses {
    /// Uses this folder. The first answer makes it.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self(folder.into().into())
    }

    /// Uses the folder `responses` in the folder of these settings.
    #[must_use]
    pub fn of(config: &HostConfig) -> Self {
        Self::new(config.state_root.join("responses"))
    }

    /// Works on the files of this user while nobody else does.
    async fn with<T: Send + 'static>(
        &self,
        owner: &ResponseOwner,
        work: impl FnOnce(&Files) -> StoreResult<T> + Send + 'static,
    ) -> StoreResult<T> {
        let folder = match owner.user.as_deref() {
            Some(user) => format!("user-{}", hash(user)),
            None => "anonymous".to_owned(),
        };
        let folder = self.0.join("partitions-v1").join(folder);
        let done: Result<StoreResult<T>> =
            exclusively(folder, move |path| Ok(work(&Files(path.to_owned())))).await;
        done.unwrap_or_else(|_| Err(damaged("The work on the files of an answer did not end.")))
    }
}

impl ResponseStore for FileResponses {
    fn create<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
        input: Vec<JsonMap>,
        history: Vec<String>,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.with(owner, move |files| files.create(response, &input, history)))
    }

    fn get<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<JsonMap>>> {
        let id = id.to_owned();
        Box::pin(self.with(owner, move |files| files.get(&id)))
    }

    fn update<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(self.with(owner, move |files| files.update(response)))
    }

    fn delete<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let id = id.to_owned();
        Box::pin(self.with(owner, move |files| files.delete(&id)))
    }

    fn input_items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
        page: ItemPage,
    ) -> BoxFuture<'a, StoreResult<Option<Vec<JsonMap>>>> {
        let id = id.to_owned();
        Box::pin(self.with(owner, move |files| files.input_items(&id, &page)))
    }

    fn items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        ids: &'a [String],
    ) -> BoxFuture<'a, StoreResult<Vec<Option<JsonMap>>>> {
        let ids = ids.to_vec();
        Box::pin(self.with(owner, move |files| {
            ids.iter().map(|id| files.item(id)).collect()
        }))
    }

    fn history<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        previous: Option<&'a str>,
        conversation: Option<&'a str>,
        limit: Option<usize>,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>> {
        let (previous, conversation) =
            (previous.map(str::to_owned), conversation.map(str::to_owned));
        Box::pin(self.with(owner, move |files| {
            files.history(previous, conversation.as_deref(), limit)
        }))
    }
}
