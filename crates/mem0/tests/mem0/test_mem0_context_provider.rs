//! `test_mem0_context_provider.py`.

mod after_run;
mod before_run;
mod filters;
mod isolation;

mod test_init {
    use std::time::Duration;

    use agent_framework_core::types::{JsonMap, Message};
    use agent_framework_core::{ContextProvider, Session, Values};
    use agent_framework_mem0::{
        DEFAULT_CONTEXT_PROMPT, Mem0Client, Mem0Service, MemoryScope, MemoryScopes,
    };
    use agent_framework_testkit::FakeTransport;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use crate::support::{before, platform};

    #[test]
    fn test_init_with_all_params() {
        let storage = MemoryScope::user("user1")
            .with_agent("agent1")
            .with_application("app1");
        let search = MemoryScope::user("user2")
            .with_agent("agent2")
            .with_application("app2");
        let provider = platform(&FakeTransport::new())
            .with_id("mem0")
            .with_context_prompt("Custom prompt")
            .store_for(storage.clone())
            .search_for(search.clone());
        assert_eq!(provider.id(), "mem0");
        assert_eq!(provider.context_prompt(), "Custom prompt");
        let expected = MemoryScopes::new(storage).with_search(search);
        assert_eq!(provider.scopes(&Session::new()).unwrap(), expected);
    }

    #[test]
    fn test_init_search_scope_defaults_to_none() {
        let storage = MemoryScope::user("u1")
            .with_agent("a1")
            .with_application("app1");
        let provider = platform(&FakeTransport::new()).store_for(storage);
        assert_eq!(provider.scopes(&Session::new()).unwrap().search, None);
    }

    #[tokio::test]
    async fn test_init_default_context_prompt() {
        let provider = platform(&FakeTransport::new()).store_for(MemoryScope::user("u1"));
        assert_eq!(provider.context_prompt(), DEFAULT_CONTEXT_PROMPT);
        assert!(before(&provider, vec![Message::user("x")]).await.is_ok());
    }

    /// The key goes into the header of each request, and nowhere else.
    #[tokio::test]
    async fn test_init_auto_creates_client_when_none() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut text = String::new();
            let mut buffer = [0; 4096];
            while !text.ends_with('}') {
                let read = socket.read(&mut buffer).await.unwrap();
                text.push_str(std::str::from_utf8(&buffer[..read]).unwrap());
            }
            let answer = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n[]";
            socket.write_all(answer.as_bytes()).await.unwrap();
            text
        });
        let client = Mem0Client::platform_at(&address, "test-key").unwrap();
        assert_eq!(client.service(), Mem0Service::Platform);
        assert!(!format!("{client:?}").contains("test-key"));
        let filters: JsonMap = MemoryScope::user("u1").filters();
        let values = Values::new();
        let search = client.search("hello", &filters, &values);
        let limit = Duration::from_secs(20);
        let found = tokio::time::timeout(limit, search).await.unwrap().unwrap();
        assert_eq!(found, []);
        let sent = server.await.unwrap();
        assert!(
            sent.starts_with("POST /v3/memories/search/ HTTP/1.1"),
            "{sent}"
        );
        assert!(sent.contains("authorization: Token test-key"), "{sent}");
    }
}
