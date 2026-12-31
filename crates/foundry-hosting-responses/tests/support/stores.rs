//! Stores for answers that do not do what they should.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{StoreError, StoreResult};
use agent_framework_foundry_hosting_responses::{ItemPage, ResponseOwner, ResponseStore};
use tokio::sync::Semaphore;

/// What a store does with a write.
#[derive(Clone, Default)]
enum Fault {
    #[default]
    None,
    /// It never ends.
    Frozen,
    Fails(StoreError),
    /// It waits for a permit.
    Waits(Arc<Semaphore>),
}

/// A store whose writes can break.
pub(crate) struct Faulty {
    store: Arc<dyn ResponseStore>,
    create: Mutex<Fault>,
    update: Mutex<Fault>,
    history: Mutex<Fault>,
    change: Option<fn(&mut JsonMap)>,
    histories: AtomicUsize,
    updates: AtomicUsize,
}

impl Faulty {
    fn new(store: Arc<dyn ResponseStore>) -> Self {
        Self {
            store,
            create: Mutex::default(),
            update: Mutex::default(),
            history: Mutex::default(),
            change: None,
            histories: AtomicUsize::new(0),
            updates: AtomicUsize::new(0),
        }
    }

    pub(crate) fn fails_history(store: Arc<dyn ResponseStore>, error: StoreError) -> Self {
        let store = Self::new(store);
        *store.history.lock().unwrap() = Fault::Fails(error);
        store
    }

    /// Each read of a history needs a permit.
    pub(crate) fn waits_for_history(store: Arc<dyn ResponseStore>, gate: Arc<Semaphore>) -> Self {
        let store = Self::new(store);
        *store.history.lock().unwrap() = Fault::Waits(gate);
        store
    }

    /// Each update needs a permit.
    pub(crate) fn waits_to_update(store: Arc<dyn ResponseStore>, gate: Arc<Semaphore>) -> Self {
        let store = Self::new(store);
        *store.update.lock().unwrap() = Fault::Waits(gate);
        store
    }

    /// Reads of a history work again.
    pub(crate) fn heal(&self) {
        *self.history.lock().unwrap() = Fault::None;
    }

    /// How many reads of a history began.
    pub(crate) fn histories(&self) -> usize {
        self.histories.load(Ordering::SeqCst)
    }

    /// How many updates began.
    pub(crate) fn updates(&self) -> usize {
        self.updates.load(Ordering::SeqCst)
    }

    /// Items that somebody asks for by their ids are changed.
    pub(crate) fn changes_items(store: Arc<dyn ResponseStore>, change: fn(&mut JsonMap)) -> Self {
        Self {
            change: Some(change),
            ..Self::new(store)
        }
    }

    /// New answers get into the store, and no later state of them.
    pub(crate) fn frozen(store: Arc<dyn ResponseStore>) -> Self {
        let store = Self::new(store);
        *store.update.lock().unwrap() = Fault::Frozen;
        store
    }

    pub(crate) fn fails_to_create(store: Arc<dyn ResponseStore>, error: StoreError) -> Self {
        let store = Self::new(store);
        *store.create.lock().unwrap() = Fault::Fails(error);
        store
    }

    pub(crate) fn fails_to_update(store: Arc<dyn ResponseStore>, error: StoreError) -> Self {
        let store = Self::new(store);
        *store.update.lock().unwrap() = Fault::Fails(error);
        store
    }
}

async fn meet(fault: Fault) -> StoreResult<()> {
    match fault {
        Fault::None => Ok(()),
        Fault::Frozen => std::future::pending().await,
        Fault::Fails(error) => Err(error),
        Fault::Waits(gate) => {
            gate.acquire().await.unwrap().forget();
            Ok(())
        }
    }
}

impl ResponseStore for Faulty {
    fn create<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
        input: Vec<JsonMap>,
        history: Vec<String>,
    ) -> BoxFuture<'a, StoreResult<()>> {
        let fault = self.create.lock().unwrap().clone();
        Box::pin(async move {
            meet(fault).await?;
            self.store.create(owner, response, input, history).await
        })
    }

    fn get<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<JsonMap>>> {
        self.store.get(owner, id)
    }

    fn update<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
    ) -> BoxFuture<'a, StoreResult<()>> {
        self.updates.fetch_add(1, Ordering::SeqCst);
        let fault = self.update.lock().unwrap().clone();
        Box::pin(async move {
            meet(fault).await?;
            self.store.update(owner, response).await
        })
    }

    fn delete<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        self.store.delete(owner, id)
    }

    fn input_items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
        page: ItemPage,
    ) -> BoxFuture<'a, StoreResult<Option<Vec<JsonMap>>>> {
        self.store.input_items(owner, id, page)
    }

    fn items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        ids: &'a [String],
    ) -> BoxFuture<'a, StoreResult<Vec<Option<JsonMap>>>> {
        Box::pin(async move {
            let mut items = self.store.items(owner, ids).await?;
            if let Some(change) = self.change {
                items.iter_mut().flatten().for_each(change);
            }
            Ok(items)
        })
    }

    fn history<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        previous: Option<&'a str>,
        conversation: Option<&'a str>,
        limit: Option<usize>,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>> {
        self.histories.fetch_add(1, Ordering::SeqCst);
        let fault = self.history.lock().unwrap().clone();
        Box::pin(async move {
            meet(fault).await?;
            let history = self.store.history(owner, previous, conversation, limit);
            history.await
        })
    }
}
