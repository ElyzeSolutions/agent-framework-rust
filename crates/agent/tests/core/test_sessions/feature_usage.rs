//! Each operation of a session store sets the bit of the stores.

use agent_framework_agent::{FileSessionStore, MemorySessionStore, SessionKey, SessionStore};
use agent_framework_core::Session;
use agent_framework_core::telemetry::FreshProcess;

/// `1 << 17`.
const SESSION_STORE: &str = "v1.20000";

async fn each_operation_marks(store: &dyn SessionStore) {
    let process = FreshProcess::start();
    let key = SessionKey::new("session-1").unwrap();
    let check = |operation: &str| {
        assert_eq!(
            process.token().as_deref(),
            Some(SESSION_STORE),
            "{operation}"
        );
        process.reset();
    };
    store.load(&key).await.unwrap();
    check("load");
    store.save(&key, &Session::default()).await.unwrap();
    check("save");
    store.delete(&key).await.unwrap();
    check("delete");
}

mod test_session_store {
    use super::*;

    #[tokio::test]
    async fn test_operations_mark_feature_usage() {
        each_operation_marks(&MemorySessionStore::new()).await;
    }
}

mod test_file_session_store {
    use super::*;

    #[tokio::test]
    async fn test_operations_mark_feature_usage() {
        let folder = tempfile::tempdir().unwrap();
        each_operation_marks(&FileSessionStore::new(folder.path()).unwrap()).await;
    }
}
