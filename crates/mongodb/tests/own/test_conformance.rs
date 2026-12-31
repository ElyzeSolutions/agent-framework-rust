//! The tests that each store runs.

use std::time::Duration;

use agent_framework_mongodb::{MongoSettings, MongoStore};
use agent_framework_vectors::conformance::Suite;
use agent_framework_vectors::{Field, FieldType};

use crate::support::Fake;

/// The store has no search that uses an index for words, and the index for vectors does not know lists. So it refuses such a field.
fn fitting(field: Field) -> Field {
    let is_list = matches!(field.ty(), Some(FieldType::List(_)));
    match field.ty() {
        Some(ty) if field.is_full_text_indexed() || is_list => {
            let plain = Field::data(field.name(), ty.clone()).stored_as(field.storage_name());
            if is_list { plain } else { plain.indexed() }
        }
        _ => field,
    }
}

fn suite() -> Suite {
    Suite::new()
        .adapt(fitting)
        .skip("list_order", "MongoDB has null before all other values.")
        .skip("metrics", "MongoDB gives its own score between 0 and 1.")
}

#[tokio::test]
async fn the_store_follows_the_contract() {
    let fake = Fake::new().await;
    // Longer lists come in more than one answer.
    fake.change(|tables| tables.page = Some(7));
    let report = suite().run(&MongoStore::new(fake.database().await)).await;
    println!("{report}");
    report.assert();
    assert!(fake.commands("getMore").len() > 10);
}

#[tokio::test]
#[ignore = "needs MongoDB Atlas in MONGODB_TEST_URI"]
async fn a_real_server_follows_the_contract() {
    let uri = std::env::var("MONGODB_TEST_URI").unwrap();
    let settings = MongoSettings::new().uri(uri).database_name("af_test");
    let store = MongoStore::connect(&settings).await.unwrap();
    // The index for search sees a new record a little later.
    let suite = suite().patience(Duration::from_secs(60));
    let report = suite.run(&store).await;
    println!("{report}");
    report.assert();
}
