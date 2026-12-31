//! The same rules with the emulator of Microsoft. Start it with `azurite --blobPort 10000`.

use agent_framework_agent::SessionStore;
use agent_framework_azure_storage::{BlobCredential, BlobSessionStore, SessionChanged};

use crate::support::{key, session, text, write};

/// The public key of the emulator.
const KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

#[tokio::test]
#[ignore = "needs Azurite at 127.0.0.1:10000"]
async fn the_emulator_takes_each_request() {
    let address = "http://127.0.0.1:10000/devstoreaccount1";
    let container = format!("sessions-{}", std::process::id());
    let store = || {
        let credential = BlobCredential::key("devstoreaccount1", KEY).unwrap();
        let store = BlobSessionStore::connect(address, &container, credential).unwrap();
        store.name_prefix("a b/\u{e9}+c").unwrap()
    };
    let key = key("1", &[("agent", "a"), ("user", "u")]);
    let (here, there) = (store(), store());
    here.delete(&key).await.unwrap();
    assert!(here.load(&key).await.unwrap().is_none());
    here.save(&key, &session("one")).await.unwrap();

    let own = here.load(&key).await.unwrap().unwrap();
    let other = there.load(&key).await.unwrap().unwrap();
    write(&other, "other");
    there.save(&key, &other).await.unwrap();
    there.save(&key, &other).await.unwrap();
    for stale in [&own, &session("new")] {
        let error = here.save(&key, stale).await.unwrap_err();
        let source = std::error::Error::source(&error).unwrap();
        assert!(source.is::<SessionChanged>(), "{source}");
    }
    assert_eq!(text(&here.load(&key).await.unwrap().unwrap()), "other");

    here.delete(&key).await.unwrap();
    let error = there.save(&key, &other).await.unwrap_err();
    assert!(
        std::error::Error::source(&error)
            .unwrap()
            .is::<SessionChanged>()
    );
    assert!(here.load(&key).await.unwrap().is_none());
}
