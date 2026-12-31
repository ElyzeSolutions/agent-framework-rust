//! The connection of the fake server.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use mongodb::bson::{Document, doc};
use mongodb::{Client, Database};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

use super::tables::{Table, Tables, refusal};

const MESSAGE: i32 = 2013;

/// What goes wrong with one command.
pub enum Trouble {
    /// The server refuses it with this code and name.
    Refuse(i32, &'static str),
    /// The server gives this answer and does nothing.
    Answer(Document),
    /// The connection breaks after the command came.
    Break,
    /// No answer ever comes.
    Silence,
    /// Another program does this just before the command.
    Before(Box<dyn FnOnce(&mut Tables) + Send>),
}

#[derive(Default)]
struct State {
    seen: Vec<Document>,
    greetings: Vec<Document>,
    tables: Tables,
    troubles: Vec<(String, Trouble)>,
}

/// The server. It goes away with the value, and all its connections too.
pub struct Fake {
    state: Arc<Mutex<State>>,
    port: u16,
    _work: JoinSet<()>,
}

fn name_of(command: &Document) -> &str {
    command.keys().next().map_or("", String::as_str)
}

impl Fake {
    pub async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let mut work = JoinSet::new();
        let shared = Arc::clone(&state);
        work.spawn(async move {
            let mut connections = JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                connections.spawn(serve(stream, Arc::clone(&shared)));
            }
        });
        Self {
            state,
            port,
            _work: work,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// The address of the server.
    pub fn uri(&self) -> String {
        format!(
            "mongodb://127.0.0.1:{}/?serverSelectionTimeoutMS=2000&directConnection=true",
            self.port
        )
    }

    pub async fn client(&self) -> Client {
        Client::with_uri_str(self.uri()).await.unwrap()
    }

    pub async fn database(&self) -> Database {
        self.client().await.database("vectors")
    }

    /// The commands until now, without the greetings of the driver.
    pub fn seen(&self) -> Vec<Document> {
        self.lock().seen.clone()
    }

    /// The commands with this name.
    pub fn commands(&self, name: &str) -> Vec<Document> {
        let mut seen = self.seen();
        seen.retain(|command| name_of(command) == name);
        seen
    }

    /// The names of the commands, in order.
    pub fn names(&self) -> Vec<String> {
        let seen = self.seen();
        seen.iter().map(|it| name_of(it).to_owned()).collect()
    }

    /// The first message of each connection. It says who connects.
    pub fn greetings(&self) -> Vec<Document> {
        self.lock().greetings.clone()
    }

    pub fn forget(&self) {
        self.lock().seen.clear();
    }

    /// The next command with this name goes wrong. More of them come one after the other.
    pub fn trouble(&self, command: &str, trouble: Trouble) {
        self.lock().troubles.push((command.to_owned(), trouble));
    }

    pub fn change<T>(&self, change: impl FnOnce(&mut Tables) -> T) -> T {
        change(&mut self.lock().tables)
    }

    /// A collection as it is now.
    pub fn table(&self, name: &str) -> Table {
        let table = self.lock().tables.all.get(name).cloned();
        table.unwrap_or_else(|| panic!("there is no collection {name}"))
    }
}

async fn read(stream: &mut TcpStream) -> std::io::Result<(i32, Document)> {
    let length = stream.read_i32_le().await?;
    let request = stream.read_i32_le().await?;
    stream.read_i32_le().await?;
    assert_eq!(stream.read_i32_le().await?, MESSAGE);
    let mut body = vec![0; usize::try_from(length).unwrap() - 16];
    stream.read_exact(&mut body).await?;
    // Four bytes for the flags, and one byte for the kind of the only section.
    assert_eq!(body[4], 0);
    let command = Document::from_reader(&body[5..]).unwrap();
    Ok((request, command))
}

async fn write(stream: &mut TcpStream, request: i32, answer: &Document) -> std::io::Result<()> {
    let answer = answer.to_vec().unwrap();
    let length = i32::try_from(answer.len() + 21).unwrap();
    let mut message = Vec::new();
    for number in [length, 1, request, MESSAGE, 0] {
        message.extend(number.to_le_bytes());
    }
    message.push(0);
    message.extend(answer);
    stream.write_all(&message).await
}

fn greeting() -> Document {
    doc! {
        "ok": 1,
        "helloOk": true,
        "ismaster": true,
        "isWritablePrimary": true,
        "minWireVersion": 0,
        "maxWireVersion": 21,
        "maxBsonObjectSize": 16 * 1024 * 1024,
        "maxMessageSizeBytes": 48_000_000,
        "maxWriteBatchSize": 100_000,
        "logicalSessionTimeoutMinutes": 30,
    }
}

async fn serve(mut stream: TcpStream, state: Arc<Mutex<State>>) {
    while let Ok((request, command)) = read(&mut stream).await {
        let name = name_of(&command).to_owned();
        if matches!(name.as_str(), "hello" | "isMaster") {
            state.lock().unwrap().greetings.push(command);
            if write(&mut stream, request, &greeting()).await.is_err() {
                return;
            }
            continue;
        }
        // Another task can work between two commands, as with a real server.
        tokio::task::yield_now().await;
        let trouble = {
            let mut state = state.lock().unwrap();
            state.seen.push(command.clone());
            let mut troubles = state.troubles.iter();
            let place = troubles.position(|(wanted, _)| *wanted == name);
            place.map(|place| state.troubles.remove(place).1)
        };
        let run = || state.lock().unwrap().tables.run(&command);
        let answer = match trouble {
            None => run(),
            Some(Trouble::Refuse(code, name)) => refusal(code, name, "the words of the server"),
            Some(Trouble::Answer(answer)) => answer,
            Some(Trouble::Break) => return,
            Some(Trouble::Silence) => {
                tokio::time::sleep(Duration::from_secs(3600)).await;
                return;
            }
            Some(Trouble::Before(change)) => {
                change(&mut state.lock().unwrap().tables);
                run()
            }
        };
        if write(&mut stream, request, &answer).await.is_err() {
            return;
        }
    }
}
