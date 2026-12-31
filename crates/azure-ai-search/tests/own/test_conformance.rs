//! The tests that each store runs.

use std::time::Duration;

use agent_framework_azure_ai_search::{AzureSearchSettings, AzureSearchStore, SearchConnection};
use agent_framework_vectors::Field;
use agent_framework_vectors::conformance::{Outcome, Suite};
use serde_json::json;

use crate::support::server::server;
use crate::support::{OPTIONS, PREVIEW, preview, version};

/// Lists can have an order only of sortable fields.
fn fitting(field: Field) -> Field {
    let is_list = field.name() == "tags";
    if field.as_vector().is_some() || is_list {
        return field;
    }
    field.provider_option(OPTIONS, json!({ "sortable": true }))
}

fn suite() -> Suite {
    let score = "The score is one of the service, and not the value of the metric.";
    let order =
        "The service puts null first in an ascending order. An own test has the other orders.";
    let suite = Suite::new().adapt(fitting);
    suite.skip("metrics", score).skip("list_order", order)
}

#[tokio::test]
async fn the_store_follows_the_contract() {
    let store = AzureSearchStore::new(preview(&server()));
    let report = suite().run(&store).await;
    println!("{report}");
    report.assert();
    // This store has the search with words, so these checks must not be left out.
    for check in ["hybrid", "search_threshold"] {
        let passed = (check.to_owned(), Outcome::Passed);
        assert!(report.outcomes.contains(&passed), "{report}");
    }
}

#[tokio::test]
#[ignore = "needs a search service in the variables AZURE_SEARCH_ENDPOINT and AZURE_SEARCH_API_KEY"]
async fn a_real_service_follows_the_contract() {
    let settings = AzureSearchSettings::from_environment().unwrap();
    let connection = SearchConnection::with_key(&settings).unwrap();
    let store = AzureSearchStore::new(connection.api_version(version(PREVIEW)));
    let report = suite().patience(Duration::from_secs(30)).run(&store).await;
    println!("{report}");
    report.assert();
}
