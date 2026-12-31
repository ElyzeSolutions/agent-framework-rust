//! A server with a fake Telegram.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use agent_framework_hosting::AgentState;
use agent_framework_hosting_telegram::{
    ChatRule, TelegramBot, TelegramServer, TelegramServerBuilder,
};
use agent_framework_testkit::{ActingAgent, FakeTransport, HttpReply, in_time};
use axum::body::{Body, to_bytes};
use http::{Request, StatusCode};
use serde_json::{Value, json};
use tower_service::Service as _;

pub const SECRET: &str = "webhook-secret_1";
pub const BOT: i64 = 123;
/// Ana writes in a private chat, and Ana and Ben write in a group.
pub const ANA: i64 = 777;
pub const BEN: i64 = 888;
pub const GROUP: i64 = -555;

/// Telegram, with ids for new messages from 1000 on.
pub fn telegram() -> FakeTransport {
    FakeTransport::new().otherwise(good())
}

pub fn good() -> HttpReply {
    let next = AtomicI64::new(1000);
    HttpReply::decide(move |request| {
        let result = match request.path.as_str() {
            "sendMessage" => json!({"message_id": next.fetch_add(1, Ordering::SeqCst)}),
            "getMe" => json!({"id": BOT, "username": "my_bot"}),
            _ => json!(true),
        };
        HttpReply::json(&json!({"ok": true, "result": result}))
    })
}

pub fn refuses(code: u16, description: &str, pause: Option<u64>) -> HttpReply {
    let mut body = json!({"ok": false, "error_code": code, "description": description});
    if let Some(pause) = pause {
        body["parameters"] = json!({"retry_after": pause});
    }
    HttpReply::status(StatusCode::from_u16(code).unwrap(), body.to_string())
}

pub struct Site {
    pub agent: ActingAgent,
    pub methods: FakeTransport,
    pub server: TelegramServer,
}

impl Site {
    pub fn new(agent: ActingAgent) -> Self {
        Self::with(agent, telegram(), |builder| builder)
    }

    pub fn with(
        agent: ActingAgent,
        methods: FakeTransport,
        change: impl FnOnce(TelegramServerBuilder) -> TelegramServerBuilder,
    ) -> Self {
        Self::with_files(agent, methods, FakeTransport::new(), change)
    }

    pub fn with_files(
        agent: ActingAgent,
        methods: FakeTransport,
        files: FakeTransport,
        change: impl FnOnce(TelegramServerBuilder) -> TelegramServerBuilder,
    ) -> Self {
        let bot = TelegramBot::with_transports(BOT, Arc::new(methods.clone()), Arc::new(files));
        let state = AgentState::new(agent.clone());
        let chats = ChatRule::chats([ANA, GROUP]);
        let builder = TelegramServer::builder(state, bot, SECRET.into(), chats);
        Self {
            agent,
            methods,
            server: change(builder).build().unwrap(),
        }
    }

    pub async fn post(&self, secret: Option<&str>, body: impl Into<Body>) -> (u16, String) {
        let mut request = Request::builder().method("POST").uri("/");
        if let Some(secret) = secret {
            request = request.header("X-Telegram-Bot-Api-Secret-Token", secret);
        }
        let request = request.body(body.into()).unwrap();
        in_time(async {
            let answer = self.server.router().call(request).await.unwrap();
            let status = answer.status().as_u16();
            let body = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
            (status, String::from_utf8(body.to_vec()).unwrap())
        })
        .await
    }

    /// Sends an update with the secret and gives the status.
    pub async fn update(&self, update: &Value) -> u16 {
        self.post(Some(SECRET), update.to_string()).await.0
    }

    /// Sends an update, waits for the end of its run, and gives the method and the text of each call so far.
    pub async fn finish(&self, update: &Value) -> Vec<String> {
        assert_eq!(self.update(update).await, 200);
        self.closed().await
    }

    pub async fn closed(&self) -> Vec<String> {
        in_time(self.server.close(std::time::Duration::from_mins(60))).await;
        self.calls()
    }

    pub fn calls(&self) -> Vec<String> {
        let paths = self.methods.paths();
        let calls = paths.iter().zip(self.methods.bodies());
        let line = |(path, body): (&String, Value)| {
            let text = body["text"].as_str().or(body["photo"].as_str());
            let method = path.strip_prefix("POST ").unwrap();
            format!("{method} {}", text.unwrap_or_default())
                .trim_end()
                .to_owned()
        };
        calls.map(line).collect()
    }

    /// Waits until this is true.
    pub async fn until(&self, what: impl Fn(&Self) -> bool) {
        in_time(async {
            while !what(self) {
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
        })
        .await;
    }
}

/// A text of a person in the private chat of Ana or in the group.
pub fn says(update_id: i64, chat: i64, person: i64, text: &str) -> Value {
    sends(update_id, chat, person, &json!({"text": text}))
}

pub fn sends(update_id: i64, chat: i64, person: i64, fields: &Value) -> Value {
    let kind = if chat == person {
        "private"
    } else {
        "supergroup"
    };
    let mut message = json!({
        "message_id": update_id,
        "chat": {"id": chat, "type": kind},
        "from": {"id": person, "is_bot": false, "first_name": "A"},
    });
    let fields = fields.as_object().unwrap().clone();
    message.as_object_mut().unwrap().extend(fields);
    json!({"update_id": update_id, "message": message})
}
