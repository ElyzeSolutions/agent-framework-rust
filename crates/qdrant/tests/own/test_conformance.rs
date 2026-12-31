//! The tests that each store runs.

use agent_framework_qdrant::{QdrantSettings, QdrantStore};
use agent_framework_vectors::conformance::Suite;
use agent_framework_vectors::{Field, Metric};
use uuid::Uuid;

use crate::support::server::Server;

/// A short name as a UUID. The order stays the same.
fn uuid(name: &str) -> Option<String> {
    if name.is_empty() || name.len() > 16 || !name.is_ascii() {
        return None;
    }
    let mut bytes = [0; 16];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    Some(Uuid::from_bytes(bytes).to_string())
}

/// Qdrant has a full-text index, but this store has no search that uses it, so it refuses the field. The default metric of Qdrant
/// changes the length of a vector, and a check compares the numbers.
fn fitting(field: Field) -> Field {
    if field
        .as_vector()
        .is_some_and(|vector| vector.metric == Metric::Default)
    {
        return field.metric(Metric::DotProduct);
    }
    match field.ty() {
        Some(ty) if field.is_full_text_indexed() => {
            Field::data(field.name(), ty.clone()).stored_as(field.storage_name())
        }
        _ => field,
    }
}

fn suite() -> Suite {
    let order = "Qdrant can list only in the order of the keys.";
    let suite = Suite::new().adapt(fitting).text_keys(uuid);
    suite.skip("list_order", order)
}

#[tokio::test]
async fn the_store_follows_the_contract() {
    let server = Server::new();
    let report = suite().run(&QdrantStore::over(server.service)).await;
    println!("{report}");
    report.assert();
}

#[tokio::test]
#[ignore = "needs a Qdrant server in QDRANT_TEST_URL"]
async fn a_real_server_follows_the_contract() {
    let url = std::env::var("QDRANT_TEST_URL").unwrap();
    // The key is in `QDRANT_API_KEY`, if the server wants one.
    let settings = QdrantSettings::from_environment().unwrap().url(url);
    let store = QdrantStore::connect(&settings).unwrap();
    let report = suite().run(&store).await;
    println!("{report}");
    report.assert();
}
