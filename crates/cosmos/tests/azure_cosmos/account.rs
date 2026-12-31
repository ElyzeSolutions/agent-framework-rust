//! A real account or an emulator, from the variables `AZURE_COSMOS_*`.

use agent_framework_cosmos::{CosmosClient as _, Credential, RestClient};

fn variable(name: &str) -> String {
    std::env::var(format!("AZURE_COSMOS_{name}")).unwrap()
}

/// Runs a test with the name of a new container, and deletes the container also when the test fails.
pub async fn with_container<F: Future<Output = ()> + Send + 'static>(
    test: impl FnOnce(String) -> F,
) {
    let name = format!("{}-{}", variable("CONTAINER_NAME"), uuid::Uuid::new_v4());
    let result = tokio::spawn(test(name.clone())).await;
    let key = Credential::key(&variable("KEY")).unwrap();
    let client = RestClient::connect(&variable("ENDPOINT"), key).unwrap();
    let database = variable("DATABASE_NAME");
    let deleted = client.delete_container(&database, &name).await;
    result.unwrap();
    deleted.unwrap();
}
