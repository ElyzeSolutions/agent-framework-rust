//! The tasks of one owner in the state store of the service.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_a2a::protocol::{
    A2AError, ListTasksRequest, ListTasksResponse, Task, TaskState,
};
use agent_framework_a2a::server::TaskStore;
use agent_framework_a2a::server::pagination::resolve_page_size;
use agent_framework_a2a::server::task_store::TaskVersion;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{CallId, StateStore, StateStores, StoreError, WriteRule};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use tokio::sync::OnceCell;

use crate::caller::{call_of_request, sha256};
use crate::runs::{Known, Run, Runs};

/// The place of the task in its value.
const TASK: &str = "task";
/// The longest key that the service takes.
const LONGEST_KEY: usize = 128;
/// How many tasks one request for a list reads. The service cannot search, so each task is a request of its own.
const LONGEST_SCAN: usize = 200;
/// How many times a cancel tries again when somebody else writes the task.
const TRIES: usize = 3;
/// The SDK does not read this number. The marks of the store do its work.
const VERSION: TaskVersion = 1;

pub(crate) struct StateTasks {
    stores: Arc<dyn StateStores>,
    name: String,
    owner: String,
    runs: Arc<Runs>,
    store: OnceCell<Arc<dyn StateStore>>,
}

/// A caller learns only that the store failed.
fn failed(what: &str, error: &StoreError) -> A2AError {
    // Safe in a log: `what` is a word of this file.
    tracing::error!(error = %log_text(error), "the task store could not {what} a task");
    A2AError::internal("The task store failed.")
}

fn lost() -> A2AError {
    A2AError::internal("Another request changed this task.")
}

fn key_of(task_id: &str) -> String {
    let key = URL_SAFE_NO_PAD.encode(task_id);
    if key.len() <= LONGEST_KEY {
        key
    } else {
        sha256(task_id)
    }
}

fn value_of(task: &Task) -> Result<JsonMap, A2AError> {
    // The error has no part of the task, but it helps nobody either.
    let task =
        serde_json::to_value(task).map_err(|_| A2AError::internal("The task has no JSON form."))?;
    Ok([(TASK.to_owned(), task)].into_iter().collect())
}

fn task_of(mut value: JsonMap) -> Result<Task, A2AError> {
    let task = value.remove(TASK).unwrap_or(serde_json::Value::Null);
    serde_json::from_value(task).map_err(|_| {
        tracing::error!("the task store has a value that is no task");
        A2AError::internal("The task store failed.")
    })
}

/// An ended task keeps its state for ever.
fn check_change(from: &TaskState, task: &Task) -> Result<(), A2AError> {
    if from.is_terminal() && *from != task.status.state {
        let text = "This task has ended and cannot change its state.";
        return Err(A2AError::invalid_request(text));
    }
    Ok(())
}

impl StateTasks {
    pub(crate) fn new(
        stores: &Arc<dyn StateStores>,
        name: &str,
        owner: &str,
        runs: &Arc<Runs>,
    ) -> Self {
        Self {
            stores: Arc::clone(stores),
            name: format!("{name}/{owner}"),
            owner: owner.to_owned(),
            runs: Arc::clone(runs),
            store: OnceCell::new(),
        }
    }

    fn run(&self, task_id: &str) -> Option<Arc<Run>> {
        self.runs.get(&self.owner, task_id)
    }

    /// The call of the request, and for a run in the background the last call that asked for something from it.
    fn call(&self, task_id: &str) -> Option<CallId> {
        call_of_request(|| self.run(task_id).and_then(|run| run.call()))
    }

    async fn store(&self, call: Option<&CallId>) -> Result<&Arc<dyn StateStore>, A2AError> {
        let opened = self
            .store
            .get_or_try_init(|| self.stores.open(&self.name, call));
        opened.await.map_err(|error| failed("open", &error))
    }

    async fn load_key(
        &self,
        key: &str,
        call: Option<&CallId>,
    ) -> Result<Option<(Task, String)>, A2AError> {
        let found = self.store(call).await?.get(key, call).await;
        let Some(item) = found.map_err(|error| failed("read", &error))? else {
            return Ok(None);
        };
        Ok(Some((task_of(item.value)?, item.etag)))
    }

    /// The task and its mark.
    pub(crate) async fn load(&self, task_id: &str) -> Result<Option<(Task, String)>, A2AError> {
        let call = self.call(task_id);
        let found = self.load_key(&key_of(task_id), call.as_ref()).await?;
        Ok(found.filter(|(task, _)| task.id == task_id))
    }

    /// Writes the task by the rule. `None`: somebody else was faster.
    async fn write(&self, task: &Task, rule: WriteRule<'_>) -> Result<Option<String>, A2AError> {
        let call = self.call(&task.id);
        let call = call.as_ref();
        let store = self.store(call).await?;
        let key = key_of(&task.id);
        match store.put(&key, value_of(task)?, rule, call).await {
            Ok(mark) => Ok(Some(mark)),
            Err(error) if error.is_conflict() => Ok(None),
            Err(error) => Err(failed("write", &error)),
        }
    }

    /// What the writer of this task knows about it.
    async fn known(
        &self,
        run: Option<&Run>,
        task_id: &str,
    ) -> Result<(String, TaskState), A2AError> {
        match run.map(Run::known) {
            Some(Known::At(mark, state)) => Ok((mark, state)),
            Some(Known::Lost) => Err(lost()),
            Some(Known::Nothing) | None => {
                let found = self.load(task_id).await?;
                let (task, mark) = found.ok_or_else(|| A2AError::task_not_found(task_id))?;
                Ok((mark, task.status.state))
            }
        }
    }
}

#[async_trait::async_trait]
impl TaskStore for StateTasks {
    async fn create(&self, task: Task) -> Result<TaskVersion, A2AError> {
        let written = self.write(&task, WriteRule::New).await?;
        written.map(|_| VERSION).ok_or_else(lost)
    }

    async fn update(&self, task: Task) -> Result<TaskVersion, A2AError> {
        let run = self.run(&task.id);
        let run = run.as_deref();
        let (mark, state) = self.known(run, &task.id).await?;
        check_change(&state, &task)?;
        let written = self.write(&task, WriteRule::Same(&mark)).await;
        if let Some(run) = run {
            run.learn(match &written {
                Ok(Some(mark)) => Known::At(mark.clone(), task.status.state.clone()),
                // Also after another error the store can have the new task or the old one.
                Ok(None) | Err(_) => Known::Lost,
            });
        }
        written?.map(|_| VERSION).ok_or_else(lost)
    }

    async fn get(&self, task_id: &str) -> Result<Option<Task>, A2AError> {
        Ok(self.load(task_id).await?.map(|(task, _)| task))
    }

    /// The newest tasks first. The store cannot search or count: a page can be short while there is a next one, and the size of the
    /// whole list is the size of the page.
    async fn list(&self, request: &ListTasksRequest) -> Result<ListTasksResponse, A2AError> {
        let call = call_of_request(|| None);
        let call = call.as_ref();
        let wanted = resolve_page_size(request.page_size);
        let mut place = Place::read(request.page_token.as_deref())?;
        let mut tasks = Vec::new();
        let mut seen = 0;
        let mut followed = HashSet::new();
        let next = 'pages: loop {
            let page = self
                .store(call)
                .await?
                .keys(place.after.as_deref(), call)
                .await;
            let page = page.map_err(|error| failed("list", &error))?;
            for key in page.keys.iter().skip(place.offset) {
                if tasks.len() >= wanted || seen >= LONGEST_SCAN {
                    break 'pages place.write();
                }
                seen += 1;
                place.offset += 1;
                let found = self.load_key(key, call).await?;
                let found = found.map(|(task, _)| task);
                tasks.extend(found.filter(|task| is_wanted(task, request)));
            }
            // A page that came before would bring the same pages forever.
            let Some(after) = page.next.filter(|next| followed.insert(next.clone())) else {
                break String::new();
            };
            place = Place {
                offset: 0,
                after: Some(after),
            };
        };
        for task in &mut tasks {
            cut_history(task, request.history_length);
        }
        let count = i32::try_from(tasks.len()).unwrap_or(i32::MAX);
        Ok(ListTasksResponse {
            tasks,
            next_page_token: next,
            page_size: count,
            total_size: count,
        })
    }

    async fn begin_cancel(&self, task_id: &str) -> Result<Task, A2AError> {
        for _ in 0..TRIES {
            let found = self.load(task_id).await?;
            let (mut task, mark) = found.ok_or_else(|| A2AError::task_not_found(task_id))?;
            // A task that waits belongs to nobody. A task that runs belongs to its run, here or in another container.
            let waits = matches!(
                task.status.state,
                TaskState::InputRequired | TaskState::AuthRequired
            );
            if !waits {
                break;
            }
            task.status.state = TaskState::Canceled;
            task.status.message = None;
            task.status.timestamp = Some(std::time::SystemTime::now().into());
            if self.write(&task, WriteRule::Same(&mark)).await?.is_some() {
                return Ok(task);
            }
        }
        Err(A2AError::task_not_cancelable(task_id))
    }
}

/// A place in the list of all keys: the page of the store, and how many keys of it are done.
struct Place {
    offset: usize,
    after: Option<String>,
}

impl Place {
    fn read(token: Option<&str>) -> Result<Self, A2AError> {
        let Some(token) = token.filter(|token| !token.is_empty()) else {
            return Ok(Self {
                offset: 0,
                after: None,
            });
        };
        let wrong = || A2AError::invalid_params("invalid page token");
        let (offset, after) = token.split_once('.').ok_or_else(wrong)?;
        Ok(Self {
            offset: offset.parse().map_err(|_| wrong())?,
            after: Some(after.to_owned()).filter(|after| !after.is_empty()),
        })
    }

    fn write(&self) -> String {
        format!(
            "{}.{}",
            self.offset,
            self.after.as_deref().unwrap_or_default()
        )
    }
}

fn is_wanted(task: &Task, request: &ListTasksRequest) -> bool {
    let context = request.context_id.as_ref().filter(|id| !id.is_empty());
    let after = request.status_timestamp_after;
    context.is_none_or(|id| *id == task.context_id)
        && request
            .status
            .as_ref()
            .is_none_or(|state| *state == task.status.state)
        && after.is_none_or(|after| task.status.timestamp.is_some_and(|time| time >= after))
}

/// Keeps the last messages.
fn cut_history(task: &mut Task, length: Option<i32>) {
    if let (Some(length), Some(history)) = (length, &mut task.history) {
        let keep = usize::try_from(length).unwrap_or_default();
        let first = history.len().saturating_sub(keep);
        history.drain(..first);
    }
}
