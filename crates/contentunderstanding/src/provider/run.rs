//! The steps before a run.

use std::collections::HashSet;

use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_core::{Session, Tool, Turn};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::analyze::Analyzed;
use super::upload::Upload;
use super::{AT_ONCE, ContentUnderstandingProvider, texts};
use crate::document::State;
use crate::files::{NewFile, take_files};
use crate::{DocumentEntry, DocumentStatus, Source};

/// The texts for the model, in their order.
#[derive(Default)]
struct Notes(Vec<Message>);

impl Notes {
    fn add(&mut self, text: impl Into<String>) {
        self.0.push(Message::user(text.into()));
    }

    /// The text of a file and what it is.
    fn add_content(&mut self, entry: &DocumentEntry, about: String) {
        match entry.result.as_deref().filter(|text| !text.is_empty()) {
            Some(text) => {
                self.add(text);
                self.add(about);
            }
            None => self.add(texts::empty(&entry.filename)),
        }
    }
}

/// True for a file that the message of this run brought.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Age {
    New,
    Late,
}

impl ContentUnderstandingProvider {
    /// The state goes into the session at the end, in one step. So a run that somebody stops leaves no half of a file behind, and the
    /// person can send the same files again.
    pub(super) async fn prepare(&self, turn: &mut Turn) -> Result<()> {
        let before = self.state(&turn.session)?;
        let mut state = before.clone();
        let mut notes = Notes::default();
        let had_work = !state.analyses.is_empty() || !state.uploads.is_empty();
        self.finish_analyses(&mut state, &mut notes).await;
        self.finish_uploads(&mut state, &mut notes).await;
        let files = take_files(&mut turn.input);
        let is_new = had_work || !files.is_empty();
        if !files.is_empty() {
            self.read_files(files, &mut state, &mut notes).await;
        }
        let has_documents = !state.documents.is_empty();
        if is_new {
            let change = |now: &mut State| now.take_changes(&before, state);
            turn.session.update(&self.id, change)?;
        }
        if !notes.0.is_empty() {
            turn.add_messages(&self.id, notes.0);
        }
        if has_documents {
            turn.add_tool(self.list_documents(&turn.session));
        }
        if let Some(search) = &self.file_search {
            turn.add_tool(search.tool.clone());
            turn.add_instructions(texts::TOOL_RULES);
        }
        Ok(())
    }

    /// Asks for the results of files of earlier runs.
    async fn finish_analyses(&self, state: &mut State, notes: &mut Notes) {
        let analyses = std::mem::take(&mut state.analyses);
        // Without its document, nobody waits for the result.
        let known = analyses.into_iter().filter_map(|(key, pending)| {
            let entry = state.documents.get(&key)?.clone();
            Some((key, pending, entry))
        });
        let work = known.collect::<Vec<_>>().into_iter();
        let work = work.map(|(key, pending, mut entry)| async move {
            let is_done = self.resume(&mut entry, &pending).await;
            (key, entry, (!is_done).then_some(pending))
        });
        let ended: Vec<_> = stream::iter(work).buffered(AT_ONCE).collect().await;
        for (key, entry, pending) in ended {
            if let Some(pending) = pending {
                state.analyses.insert(key, pending);
                continue;
            }
            if entry.status == DocumentStatus::Failed {
                let error = entry.error.as_deref().unwrap_or_default();
                notes.add(texts::analysis_failed(&entry.filename, error));
            } else {
                state.uploads.push((key.clone(), entry.clone()));
            }
            state.documents.insert(key, entry);
        }
    }

    /// Goes on with files that the service read, but that the model cannot use yet.
    async fn finish_uploads(&self, state: &mut State, notes: &mut Notes) {
        // A time that no clock can show is no limit, here and below.
        let deadline = self
            .max_wait
            .and_then(|limit| Instant::now().checked_add(limit));
        let uploads = std::mem::take(&mut state.uploads);
        let uploads = uploads.into_iter().map(|(key, entry)| {
            // The document in the list is the newer copy.
            let entry = state.documents.get(&key).cloned().unwrap_or(entry);
            (key, entry, deadline)
        });
        let uploads = uploads.collect();
        self.make_ready(uploads, Age::Late, state, notes).await;
    }

    async fn read_files(&self, files: Vec<NewFile>, state: &mut State, notes: &mut Notes) {
        let mut accepted: HashSet<String> = HashSet::new();
        let mut new: Vec<(NewFile, Source)> = Vec::new();
        for mut file in files {
            let known = state.documents.get(&file.key);
            let is_taken = known.is_some_and(|entry| entry.status != DocumentStatus::Failed);
            if is_taken || accepted.contains(&file.key) {
                tracing::warn!("a file has the name of an earlier one and is not read");
                notes.add(texts::duplicate(&file.key));
            } else if let Some(source) = file.source.take() {
                accepted.insert(file.key.clone());
                new.push((file, source));
            } else {
                notes.add(texts::no_data(&file.key));
            }
        }
        let work = new
            .into_iter()
            .map(|(file, source)| self.analyze(file, source));
        let analyzed: Vec<Analyzed> = stream::iter(work).buffered(AT_ONCE).collect().await;
        let mut uploads = Vec::new();
        for file in analyzed {
            let Analyzed {
                key,
                entry,
                pending,
                started,
            } = file;
            // The files of an earlier failure are not waiting any more.
            state.analyses.remove(&key);
            state.uploads.retain(|(waiting, _)| *waiting != key);
            state.documents.insert(key.clone(), entry.clone());
            match entry.status {
                DocumentStatus::Failed => {
                    let error = entry.error.as_deref().unwrap_or_default();
                    notes.add(texts::not_analyzed(&entry.filename, error));
                }
                DocumentStatus::Analyzing => {
                    notes.add(texts::running(&entry.filename));
                    state.analyses.extend(pending.map(|pending| (key, pending)));
                }
                DocumentStatus::Ready | DocumentStatus::Uploading => {
                    // The analysis and the upload of a file share its time.
                    let deadline = self.max_wait.and_then(|limit| started.checked_add(limit));
                    uploads.push((key, entry, deadline));
                }
            }
        }
        self.make_ready(uploads, Age::New, state, notes).await;
    }

    /// Gives the model the texts of files, or puts them into the store.
    async fn make_ready(
        &self,
        files: Vec<(String, DocumentEntry, Option<Instant>)>,
        age: Age,
        state: &mut State,
        notes: &mut Notes,
    ) {
        let Some(search) = &self.file_search else {
            for (key, mut entry, _) in files {
                entry.status = DocumentStatus::Ready;
                let about = if age == Age::New {
                    texts::new_content(&entry.filename)
                } else {
                    texts::late_content(&entry.filename)
                };
                notes.add_content(&entry, about);
                update(state, &key, entry);
            }
            return;
        };
        let work = files
            .into_iter()
            .map(|(key, mut entry, deadline)| async move {
                let upload = self.upload(search, &key, &mut entry, deadline).await;
                (key, entry, upload)
            });
        let ended: Vec<_> = stream::iter(work).buffered(AT_ONCE).collect().await;
        for (key, entry, upload) in ended {
            let name = &entry.filename;
            match upload {
                Upload::Done if age == Age::New => notes.add(texts::new_indexed(name)),
                Upload::Done => notes.add(texts::late_indexed(name)),
                Upload::NoText => notes.add_content(&entry, texts::no_text(name)),
                Upload::Failed => notes.add(texts::not_uploaded(name)),
                Upload::Later => {
                    notes.add(texts::indexing(name));
                    state.uploads.push((key.clone(), entry.clone()));
                }
            }
            if upload == Upload::Done {
                state.file_ids.extend(entry.file_id.clone());
            }
            update(state, &key, entry);
        }
    }

    /// The model asks which files the session has. The answer is always the newest state.
    fn list_documents(&self, session: &Session) -> Tool {
        let (provider, session) = (self.clone(), session.clone());
        let schema = json!({"type": "object", "properties": {}});
        Tool::with_schema(
            "list_documents",
            texts::LIST_DESCRIPTION,
            schema,
            move |_: JsonMap, _| {
                let documents = provider.documents(&session);
                async move {
                    let list = documents?.into_iter().map(|(name, entry)| {
                        json!({
                            "name": name,
                            "status": entry.status,
                            "media_type": entry.media_type,
                            "analyzed_at": entry.analyzed_at,
                            "analysis_duration_s": entry.analysis_duration_s,
                            "upload_duration_s": entry.upload_duration_s,
                        })
                    });
                    Ok::<_, agent_framework_core::types::Error>(format!(
                        "{:#}",
                        Value::from_iter(list)
                    ))
                }
            },
        )
    }
}

/// Changes a document that the session still has.
fn update(state: &mut State, key: &str, entry: DocumentEntry) {
    if let Some(known) = state.documents.get_mut(key) {
        *known = entry;
    }
}
