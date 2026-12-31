//! The entities of one server.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_hosting::Turns;
use uuid::Uuid;

use super::folder::{EntityLoader, FoundEntity, find_entities};
use super::{Entity, EntityInfo, EntityKind, EntitySource};

/// All entities. The ones of the folder are loaded at their first use.
#[derive(Default)]
pub struct Registry {
    rows: Mutex<Rows>,
    loader: Option<Arc<dyn EntityLoader>>,
    /// Two requests do not load one entity at the same time.
    loading: Turns<String>,
}

#[derive(Default)]
struct Rows {
    all: Vec<Row>,
    /// Entities that were loaded again and still have work for the end.
    replaced: Vec<(String, Arc<Entity>)>,
}

struct Row {
    info: EntityInfo,
    found: Option<FoundEntity>,
    entity: Option<Arc<Entity>>,
    /// Grows with each reload, so work that began before does not come back.
    version: u64,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<String> = self.list().into_iter().map(|info| info.id).collect();
        f.debug_struct("Registry")
            .field("ids", &ids)
            .finish_non_exhaustive()
    }
}

impl Registry {
    /// No entities yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The entities of a folder.
    ///
    /// # Errors
    ///
    /// The folder cannot be read.
    pub fn from_folder(folder: &Path, loader: Arc<dyn EntityLoader>) -> Result<Self> {
        let found = find_entities(folder, loader.as_ref())?;
        let all = found.into_iter().map(Row::found).collect();
        Ok(Self {
            rows: Mutex::new(Rows {
                all,
                replaced: Vec::new(),
            }),
            loader: Some(loader),
            loading: Turns::default(),
        })
    }

    fn rows(&self) -> MutexGuard<'_, Rows> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds an entity of the program and gives its id.
    ///
    /// # Errors
    ///
    /// Another entity has the same id.
    pub fn add(&self, entity: Entity) -> Result<String> {
        let id = entity.shown.id.clone();
        let id = id.unwrap_or_else(|| new_id(entity.kind(), &entity.shown_name()));
        let mut rows = self.rows();
        if rows.all.iter().any(|row| row.info.id == id) {
            let text = format!("Two entities have the id '{id}'.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        rows.all.push(Row {
            info: entity.info(&id, EntitySource::InMemory),
            found: None,
            entity: Some(Arc::new(entity)),
            version: 0,
        });
        Ok(id)
    }

    /// The facts about all entities.
    #[must_use]
    pub fn list(&self) -> Vec<EntityInfo> {
        self.rows().all.iter().map(|row| row.info.clone()).collect()
    }

    /// The facts about one entity. An id wins over a name. Small and capital letters of a name are the same.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<EntityInfo> {
        let rows = self.rows();
        let by_id = rows.all.iter().find(|row| row.info.id == id);
        let by_name = || {
            let mut all = rows.all.iter();
            all.find(|row| row.info.name.to_lowercase() == id.to_lowercase())
        };
        by_id.or_else(by_name).map(|row| row.info.clone())
    }

    /// The entity, if somebody loaded it.
    #[must_use]
    pub fn loaded(&self, id: &str) -> Option<Arc<Entity>> {
        self.rows().row(id)?.entity.clone()
    }

    /// The entity. The first call loads it.
    ///
    /// # Errors
    ///
    /// There is none with this id, or its file has a mistake.
    pub async fn load(&self, id: &str) -> Result<Arc<Entity>> {
        let _turn = self.loading.wait(&id.to_owned()).await;
        let (found, version) = {
            let mut rows = self.rows();
            let Some(row) = rows.row(id) else {
                let text = format!("Entity {id} not found");
                return Err(Error::new(ErrorKind::SettingNotFound, text));
            };
            if let Some(entity) = &row.entity {
                return Ok(Arc::clone(entity));
            }
            (row.found.clone(), row.version)
        };
        let failed = |error: Error| {
            let text = format!("Failed to load entity '{id}': {error}");
            Error::new(error.kind(), text).with_source(error)
        };
        let no_file = || Error::new(ErrorKind::Storage, "It has no file.");
        let found = found.ok_or_else(|| failed(no_file()))?;
        let loader = self.loader.as_ref().ok_or_else(|| failed(no_file()))?;
        let entity = Arc::new(loader.load(&found.file).await.map_err(failed)?);
        let mut rows = self.rows();
        if let Some(row) = rows.row(id).filter(|row| row.version == version) {
            let sparse = &row.info;
            let mut info = entity.info(id, EntitySource::Directory);
            info.required_env_vars.clone_from(&sparse.required_env_vars);
            info.deployment_supported = sparse.deployment_supported;
            info.deployment_reason.clone_from(&sparse.deployment_reason);
            for (name, value) in &sparse.metadata {
                info.metadata.insert(name.clone(), value.clone());
            }
            info.metadata.insert("lazy_loaded".to_owned(), true.into());
            row.info = info;
            row.entity = Some(Arc::clone(&entity));
        } else {
            rows.replace(id, Arc::clone(&entity));
        }
        drop(rows);
        tracing::info!(entity_id = id, "an entity was loaded");
        Ok(entity)
    }

    /// Forgets the entity, so the next use reads its file again. An entity of the program stays. It says whether something changed.
    pub fn invalidate(&self, id: &str) -> bool {
        let mut rows = self.rows();
        let Some(row) = rows.row(id).filter(|row| row.found.is_some()) else {
            tracing::warn!(
                entity_id = id,
                "an entity without a file cannot be loaded again"
            );
            return false;
        };
        row.version += 1;
        row.info
            .metadata
            .insert("lazy_loaded".to_owned(), false.into());
        if let Some(entity) = row.entity.take() {
            rows.replace(id, entity);
        }
        true
    }

    /// The folder of an entity, for its deployment.
    pub(crate) fn path(&self, id: &str) -> Option<PathBuf> {
        let mut rows = self.rows();
        rows.row(id)?.found.as_ref().map(|found| found.path.clone())
    }

    /// The variables that the definition reads now. The file can be another one than at the start of the server.
    pub(crate) fn variables(&self, id: &str) -> Vec<String> {
        let file = {
            let mut rows = self.rows();
            let found = rows.row(id).and_then(|row| row.found.as_ref());
            found.map(|found| found.file.clone())
        };
        let look = self.loader.as_ref().zip(file);
        let look = look.and_then(|(loader, file)| loader.look(&file));
        let variables = look.map_or_default(|look| look.variables).into_iter();
        variables.map(|variable| variable.name).collect()
    }

    /// The variables of the environment that the clients of the loader read.
    pub(crate) fn settings(&self) -> Vec<String> {
        let loader = self.loader.as_ref();
        loader.map_or_default(|loader| loader.settings())
    }

    /// Runs the work for the end of all entities, one time.
    pub async fn clean(&self) {
        let mut last = {
            let mut rows = self.rows();
            let mut last = std::mem::take(&mut rows.replaced);
            for row in &mut rows.all {
                last.extend(
                    row.entity
                        .clone()
                        .map(|entity| (row.info.id.clone(), entity)),
                );
            }
            last
        };
        for (id, entity) in last.drain(..) {
            entity.clean(&id).await;
        }
    }
}

impl Rows {
    fn row(&mut self, id: &str) -> Option<&mut Row> {
        self.all.iter_mut().find(|row| row.info.id == id)
    }

    fn replace(&mut self, id: &str, entity: Arc<Entity>) {
        if !entity.hooks.is_empty() {
            self.replaced.push((id.to_owned(), entity));
        }
    }
}

impl Row {
    fn found(found: FoundEntity) -> Self {
        let mut info = EntityInfo::new(&found.id, found.kind, title(&found.id));
        info.source = EntitySource::Directory;
        info.description = Some(String::new());
        let is_folder = found.path.is_dir();
        info.deployment_supported = is_folder;
        let reason = if is_folder {
            "Ready for deployment"
        } else {
            "Only directory-based entities can be deployed"
        };
        info.deployment_reason = Some(reason.to_owned());
        if !found.variables.is_empty() {
            info.required_env_vars = Some(found.variables.clone());
        }
        let facts = [
            ("path", found.path.to_string_lossy().into_owned().into()),
            ("discovered", true.into()),
            ("lazy_loaded", false.into()),
        ];
        for (name, value) in facts {
            info.metadata.insert(name.to_owned(), value);
        }
        Self {
            info,
            found: Some(found),
            entity: None,
            version: 0,
        }
    }
}

/// `weather_agent` becomes `Weather Agent`.
fn title(id: &str) -> String {
    let words = id.split(['_', '-']).filter(|word| !word.is_empty());
    let words = words.map(|word| {
        let mut letters = word.chars();
        let first = letters.next().map(char::to_uppercase);
        first
            .into_iter()
            .flatten()
            .chain(letters)
            .collect::<String>()
    });
    words.collect::<Vec<_>>().join(" ")
}

/// For example `agent_in_memory_weather-agent_` and 32 hexadecimal letters.
fn new_id(kind: EntityKind, name: &str) -> String {
    let mut slug = String::new();
    let mut was_small = false;
    for letter in name.chars() {
        if letter.is_alphanumeric() {
            if letter.is_uppercase() && was_small {
                slug.push('-');
            }
            was_small = letter.is_lowercase() || letter.is_numeric();
            slug.extend(letter.to_lowercase());
        } else {
            was_small = false;
            if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
        }
    }
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "entity" } else { slug };
    format!(
        "{}_in_memory_{slug}_{}",
        kind.as_str(),
        Uuid::new_v4().simple()
    )
}
