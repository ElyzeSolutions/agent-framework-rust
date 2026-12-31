//! Conversations and the runs in them.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_hosting::{AgentState, Agents, Owner, RecentSessions, ShelfLimits};
use agent_framework_hosting_openai::Page;
use agent_framework_hosting_openai::conversations::{
    Conversation, ConversationStore as _, ConversationsServer, MemoryConversations,
};
use agent_framework_hosting_openai::responses::{ResponsesReply, ResponsesServer};
use agent_framework_testkit::{Act, ActingAgent, in_time};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

fn fields(value: Value) -> agent_framework_core::types::JsonMap {
    serde_json::from_value(value).unwrap()
}

/// A person who deletes a conversation wants its messages gone, also when an answer is on its way.
#[tokio::test]
async fn a_run_in_a_deleted_conversation_leaves_no_session() {
    let owner = Owner::new("ana").unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let act = Act::Gate(Vec::new(), Arc::clone(&gate), Box::new(Act::say("Late")));
    let agent = ActingAgent::new(act);
    let sessions = Arc::new(RecentSessions::default());
    let state = AgentState::from_shared(Arc::new(agent.clone()))
        .sessions(Arc::<RecentSessions>::clone(&sessions));
    let store = Arc::new(MemoryConversations::default());
    let answers = ResponsesServer::new(state.clone())
        .conversations(Arc::<MemoryConversations>::clone(&store));
    let talks = ConversationsServer::new(store).with_agents(Agents::new().with(state).unwrap());
    let talk = talks.create(&owner, &fields(json!({}))).await.unwrap();
    let id = talk["id"].as_str().unwrap();

    let body = fields(json!({"input": "Hi", "conversation": id}));
    let (answer, ()) = in_time(async {
        tokio::join!(answers.create(&owner, &body), async {
            agent.until_open(1).await;
            talks.delete(&owner, id).await.unwrap();
            gate.add_permits(1);
        })
    })
    .await;

    assert_eq!(answer.unwrap_err().status, 500);
    assert!(sessions.is_empty());
    talks.get(&owner, id).await.unwrap_err();
}

#[tokio::test]
async fn a_run_in_a_conversation_keeps_its_session() {
    let owner = Owner::new("ana").unwrap();
    let sessions = Arc::new(RecentSessions::default());
    let state = AgentState::new(ActingAgent::saying("Hello"))
        .sessions(Arc::<RecentSessions>::clone(&sessions));
    let store = Arc::new(MemoryConversations::default());
    let answers =
        ResponsesServer::new(state).conversations(Arc::<MemoryConversations>::clone(&store));
    let talks = ConversationsServer::new(store);
    let talk = talks.create(&owner, &fields(json!({}))).await.unwrap();

    let body = fields(json!({"input": "Hi", "conversation": talk["id"]}));
    let answer = answers.create(&owner, &body).await.unwrap();

    assert!(matches!(answer, ResponsesReply::Done(_)));
    assert_eq!(sessions.len(), 1);
}

/// The store has a limit, and the list of an agent shows what is there.
#[tokio::test]
async fn the_list_of_an_agent_follows_the_limit_of_the_store() {
    let store = MemoryConversations::new(ShelfLimits {
        entries: 3,
        idle: Some(Duration::from_hours(1)),
    });
    let (ana, ben) = (Owner::new("ana").unwrap(), Owner::new("ben").unwrap());
    for count in 0..10 {
        let new = Conversation {
            id: format!("conv_{count}"),
            created_at: 7,
            metadata: fields(json!({"agent_id": "helper"})),
        };
        assert!(store.create(&ana, &new).await.unwrap());
    }

    let found = store.of_agent(&ana, "helper").await.unwrap();
    let ids: Vec<_> = found.iter().map(|talk| talk.id.as_str()).collect();
    assert_eq!(ids, ["conv_9", "conv_8", "conv_7"]);
    let rest = store.of_agent(&ana, "other").await.unwrap();
    assert!(rest.is_empty(), "{rest:?}");
    let rest = store.of_agent(&ben, "helper").await.unwrap();
    assert!(rest.is_empty(), "{rest:?}");
}

/// A conversation with an agent, without HTTP.
struct Chat {
    answers: ResponsesServer,
    talks: ConversationsServer,
    owner: Owner,
    id: String,
}

impl Chat {
    async fn new(agent: &ActingAgent) -> Self {
        let owner = Owner::new("ana").unwrap();
        let store = Arc::new(MemoryConversations::default());
        let answers = ResponsesServer::new(AgentState::new(agent.clone())).conversations(Arc::<
            MemoryConversations,
        >::clone(
            &store
        ));
        let talks = ConversationsServer::new(store);
        let talk = talks.create(&owner, &fields(json!({}))).await.unwrap();
        Self {
            answers,
            talks,
            owner,
            id: talk["id"].as_str().unwrap().to_owned(),
        }
    }

    async fn ask(&self, text: &str) {
        let body = fields(json!({"input": text, "conversation": self.id}));
        in_time(self.answers.create(&self.owner, &body))
            .await
            .unwrap();
    }

    async fn add(&self, text: &str) {
        let item = json!({"type": "message", "role": "user", "content": text});
        let body = fields(json!({"items": [item]}));
        let added = self.talks.add_items(&self.owner, &self.id, &body).await;
        added.unwrap();
    }

    /// Deletes the newest items.
    async fn delete(&self, count: usize) {
        let page = Page {
            limit: count,
            ..Page::default()
        };
        let items = self.talks.items(&self.owner, &self.id, &page).await;
        for item in items.unwrap()["data"].as_array().unwrap() {
            let id = item["id"].as_str().unwrap();
            let gone = self.talks.delete_item(&self.owner, &self.id, id).await;
            gone.unwrap();
        }
    }
}

/// The item stands in front of the answer that was on its way, so its place says nothing about who knows it.
#[tokio::test]
async fn an_item_that_comes_during_a_run_reaches_the_next_one() {
    let gate = Arc::new(Semaphore::new(0));
    let act = Act::Gate(Vec::new(), Arc::clone(&gate), Box::new(Act::say("One")));
    let agent = ActingAgent::new(act).then(Act::say("More"));
    let chat = Chat::new(&agent).await;

    tokio::join!(chat.ask("Hi"), async {
        agent.until_open(1).await;
        chat.add("While you worked").await;
        gate.add_permits(1);
    });
    chat.ask("Next").await;
    chat.ask("Last").await;

    let expected: [&[&str]; 3] = [&["Hi"], &["While you worked", "Next"], &["Last"]];
    assert_eq!(agent.inputs(), expected);
}

/// Who deletes the last item that the agent knows takes away its place, but not what comes later.
#[tokio::test]
async fn an_item_after_a_deleted_one_reaches_the_agent() {
    // The last answer, the last turn, and everything.
    for count in [1, 2, 4] {
        let agent = ActingAgent::saying("Yes");
        let chat = Chat::new(&agent).await;
        chat.ask("Hi").await;
        chat.ask("Go on").await;

        chat.delete(count).await;
        chat.add("Later").await;
        chat.ask("Next").await;
        chat.delete(1).await;
        chat.ask("Last").await;

        let expected: [&[&str]; 4] = [&["Hi"], &["Go on"], &["Later", "Next"], &["Last"]];
        assert_eq!(agent.inputs(), expected, "{count} deleted");
    }
}
