//! Agents from files.

use std::path::PathBuf;

use agent_framework_core::types::Result;
use agent_framework_core::{Agent as _, Instructions};
use agent_framework_declarative::AgentFactory;
use agent_framework_testkit::{FakeClient, in_time};

/// A file that goes away with the test.
struct File(PathBuf);

impl File {
    fn new(name: &str, text: &str) -> Self {
        let own = format!("declarative-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(own);
        std::fs::write(&path, text).unwrap();
        Self(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn factory() -> AgentFactory {
    AgentFactory::new().client(FakeClient::default())
}

fn yaml(name: &str, instructions: &str) -> String {
    format!("\nkind: Prompt\nname: {name}\ninstructions: {instructions}\n")
}

async fn not_found() {
    let path = std::env::temp_dir().join("declarative-nonexistent.yaml");
    let error = in_time(AgentFactory::new().agent_from_file(&path)).await;
    let expected = format!("YAML file not found at path: {}", path.display());
    assert_eq!(error.unwrap_err().message(), expected);
}

async fn read(file: &str, name: &str, instructions: &str) -> Result<()> {
    let file = File::new(file, &yaml(name, instructions));
    let agent = in_time(factory().agent_from_file(&file.0)).await?;
    assert_eq!(agent.info().name.as_deref(), Some(name));
    let expected = Instructions::Text(instructions.to_owned());
    assert_eq!(agent.options().instructions, Some(expected));
    Ok(())
}

mod test_agent_factory_file_path {
    use super::*;

    #[tokio::test]
    async fn test_create_agent_from_yaml_path_file_not_found() {
        not_found().await;
    }

    #[tokio::test]
    async fn test_create_agent_from_yaml_path_with_string_path() {
        let file = File::new("string.yaml", &yaml("FileAgent", "Test agent from file"));
        let path = file.0.to_str().unwrap();
        let agent = in_time(factory().agent_from_file(path)).await.unwrap();
        assert_eq!(agent.info().name.as_deref(), Some("FileAgent"));
    }

    #[tokio::test]
    async fn test_create_agent_from_yaml_path_with_path_object() {
        let read = read("path.yaml", "PathAgent", "Test agent from Path");
        read.await.unwrap();
    }

    #[tokio::test]
    async fn test_create_agent_from_yaml_path_reads_utf8() {
        let read = read("utf8.yaml", "UnicodeAgent", "政务助手 🏛️");
        read.await.unwrap();
    }
}

mod test_agent_factory_async_methods {
    use super::*;

    #[tokio::test]
    async fn test_create_agent_from_yaml_path_async_file_not_found() {
        not_found().await;
    }

    #[tokio::test]
    async fn test_create_agent_from_yaml_path_async_with_string_path() {
        let read = read("async.yaml", "AsyncPathAgent", "Test async path agent");
        read.await.unwrap();
    }

    /// The only thread of the test is busy with a task that never waits. The file is still read, because another thread does it.
    #[tokio::test]
    async fn test_create_agent_from_yaml_path_async_reads_utf8_off_event_loop() {
        let file = File::new("off.yaml", &yaml("AsyncUnicodeAgent", "政务助手 🏛️"));
        let factory = factory();
        let mut read = Box::pin(factory.agent_from_file(&file.0));
        let mut rounds = 0_u32;
        let agent = in_time(std::future::poll_fn(|context| {
            rounds += 1;
            read.as_mut().poll(context)
        }));
        let agent = agent.await.unwrap();
        // The first look at the file does not wait for it.
        assert!(rounds > 1);
        assert_eq!(agent.info().name.as_deref(), Some("AsyncUnicodeAgent"));
    }
}
