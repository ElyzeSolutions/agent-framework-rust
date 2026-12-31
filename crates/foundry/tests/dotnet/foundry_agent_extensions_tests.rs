//! `FoundryAgentExtensionsTests.cs`: the files of a project, reached from an agent.

use agent_framework_foundry::FoundryProject;
use agent_framework_foundry::files::{FilePurpose, VectorStoreOptions};

use crate::agents::builder;
use crate::requests::run;
use crate::stores::{NO_FILES, Shelf, files};

/// The project behind an agent.
fn project(shelf: &Shelf) -> FoundryProject {
    let client = builder().project(shelf.project()).agent_name("test-agent");
    let agent = client.build().unwrap().as_agent(|agent| agent).unwrap();
    agent.client().project().clone()
}

#[test]
fn upload_file_async_forwards_to_inner_foundry_chat_client_async() {
    let shelf = Shelf::default();
    let (_folder, paths) = files(&["hello"]);
    let file = run(project(&shelf).upload_file(&paths[0], FilePurpose::Assistants)).unwrap();
    assert_eq!(file.id, "file_1");
    assert_eq!(shelf.lines(), ["POST files"]);
}

#[test]
fn delete_file_async_forwards_to_inner_foundry_chat_client_async() {
    let shelf = Shelf::default();
    run(project(&shelf).delete_file("file_abc")).unwrap();
    assert_eq!(shelf.lines(), ["DELETE files/file_abc"]);
}

#[test]
fn create_vector_store_async_forwards_to_inner_foundry_chat_client_async() {
    let shelf = Shelf::default();
    let options = VectorStoreOptions::default();
    let store = run(project(&shelf).create_vector_store("kb", NO_FILES, &options)).unwrap();
    assert_eq!(store.id, "vs_abc");
    assert_eq!(shelf.lines(), ["POST vector_stores"]);
}

#[test]
fn delete_vector_store_async_forwards_to_inner_foundry_chat_client_async() {
    let shelf = Shelf::default();
    run(project(&shelf).delete_vector_store("vs_abc")).unwrap();
    assert_eq!(shelf.lines(), ["DELETE vector_stores/vs_abc"]);
}
