//! The tests that each store runs.

use agent_framework_documentdb::{DocumentDbSettings, DocumentDbStore};
use agent_framework_vectors::Field;
use agent_framework_vectors::conformance::Suite;

use crate::support::Fake;

/// A filter needs an index. The store has no search for words, so it refuses a field with an index for them.
fn fitting(field: Field) -> Field {
    match field.ty() {
        Some(ty) if !field.is_key() => {
            let ty = ty.clone();
            let field = Field::data(field.name(), ty).stored_as(field.storage_name());
            field.indexed()
        }
        _ => field,
    }
}

fn suite() -> Suite {
    let order = "Azure DocumentDB has null before all other values.";
    Suite::new().adapt(fitting).skip("list_order", order)
}

#[tokio::test]
async fn the_store_follows_the_contract() {
    let fake = Fake::new().await;
    // Longer lists come in more than one answer.
    fake.change(|tables| tables.page = Some(7));
    let store = DocumentDbStore::new(fake.database().await);
    let report = suite().run(&store).await;
    println!("{report}");
    report.assert();
}

#[tokio::test]
#[ignore = "needs Azure DocumentDB in AZURE_DOCUMENTDB_TEST_CONNECTION_STRING"]
async fn a_real_service_follows_the_contract() {
    let address = std::env::var("AZURE_DOCUMENTDB_TEST_CONNECTION_STRING").unwrap();
    let settings = DocumentDbSettings::new()
        .connection_string(address)
        .database_name("af_test");
    let store = DocumentDbStore::connect(&settings).await.unwrap();
    let report = suite().run(&store).await;
    println!("{report}");
    report.assert();
}
