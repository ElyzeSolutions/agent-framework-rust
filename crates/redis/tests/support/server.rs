//! The connections, the transactions and the troubles.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use agent_framework_redis::{RedisConnection, RedisSettings};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::data::{Data, Entry};
use super::wire::{Reply, Words, read, show};

/// What happens with a command.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// Nothing: the server runs it.
    None,
    /// The server refuses it.
    Refuse(&'static str),
    /// The connection breaks before the server sees it.
    BreakBefore,
    /// The server runs it, and the connection breaks before the answer.
    BreakAfter,
    /// The server runs it and says nothing.
    Silence,
    /// Somebody else is faster with these commands.
    After(Vec<Words>),
}

type Plan = Box<dyn FnMut(&[Vec<u8>]) -> Trouble + Send>;

#[derive(Default)]
struct Inner {
    data: Data,
    commands: Vec<(usize, Words)>,
    connections: usize,
    plan: Option<Plan>,
}

/// The server.
pub struct Fake {
    inner: Arc<Mutex<Inner>>,
    port: u16,
    /// A new number closes all connections.
    closer: watch::Sender<u64>,
}

/// The transaction of one connection.
#[derive(Default)]
struct Transaction {
    watched: Vec<(Vec<u8>, u64)>,
    queue: Option<Vec<Words>>,
    /// The server refused a command of the queue.
    is_refused: bool,
}

pub fn words(command: &[&str]) -> Words {
    command
        .iter()
        .map(|word| word.as_bytes().to_vec())
        .collect()
}

impl Fake {
    pub async fn new() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let inner = Arc::new(Mutex::new(Inner::default()));
        let (closer, closed) = watch::channel(0);
        let state = Arc::clone(&inner);
        let mut gone = closed.clone();
        tokio::spawn(async move {
            loop {
                // A test can make many servers. Each one gives its port back when the test drops it.
                let stream = tokio::select! {
                    accepted = listener.accept() => accepted,
                    () = async { while gone.changed().await.is_ok() {} } => return,
                };
                let Ok((stream, _)) = stream else { return };
                // As Redis does. Else Linux holds back the second of several small answers, for 40 ms each time. On macOS it is an
                // error when the client has left already.
                let _ = stream.set_nodelay(true);
                let number = {
                    let mut inner = state.lock().unwrap();
                    inner.connections += 1;
                    inner.connections
                };
                let (state, closed) = (Arc::clone(&state), closed.clone());
                tokio::spawn(async move {
                    let mut stream = stream;
                    let has_left = serve(&mut stream, number, state, closed).await;
                    end(stream, has_left).await;
                });
            }
        });
        Self {
            inner,
            port,
            closer,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    pub fn url(&self) -> String {
        format!("redis://127.0.0.1:{}", self.port)
    }

    pub fn connection(&self) -> RedisConnection {
        RedisConnection::new(&RedisSettings::new().url(self.url())).unwrap()
    }

    /// Decides for each command what happens. A transaction asks for its `EXEC`.
    pub fn plan(&self, plan: impl FnMut(&[Vec<u8>]) -> Trouble + Send + 'static) {
        self.lock().plan = Some(Box::new(plan));
    }

    /// The trouble happens one time, with the first command of this name.
    pub fn once(&self, name: &'static str, trouble: Trouble) {
        let mut trouble = Some(trouble);
        self.plan(move |command| {
            if command[0] == name.as_bytes() {
                return trouble.take().unwrap_or(Trouble::None);
            }
            Trouble::None
        });
    }

    pub fn close_all(&self) {
        self.closer.send_modify(|number| *number += 1);
    }

    pub fn connections(&self) -> usize {
        self.lock().connections
    }

    /// Runs a command without a connection. The list of commands does not have it.
    pub fn run(&self, command: &[&str]) -> Reply {
        self.lock().data.run(&words(command))
    }

    pub fn change(&self, change: impl FnOnce(&mut Data)) {
        change(&mut self.lock().data);
    }

    /// The commands of the program with this name, or all with an empty name. The driver says hello with `CLIENT`, which is not here.
    pub fn commands(&self, name: &str) -> Vec<Words> {
        let inner = self.lock();
        let commands = inner.commands.iter().map(|(_, words)| words);
        let fits = |words: &&Words| {
            words[0] != b"CLIENT" && (name.is_empty() || words[0] == name.as_bytes())
        };
        commands.filter(fits).cloned().collect()
    }

    /// The same as texts.
    pub fn texts(&self, name: &str) -> Vec<String> {
        self.commands(name)
            .iter()
            .map(|words| show(words))
            .collect()
    }

    pub fn forget_commands(&self) {
        self.lock().commands.clear();
    }

    pub fn entry(&self, key: &str) -> Option<Entry> {
        self.lock().data.keys.get(key.as_bytes()).cloned()
    }

    pub fn keys(&self) -> Vec<String> {
        let keys = self.lock().data.keys.keys().cloned().collect::<Vec<_>>();
        keys.into_iter()
            .map(|key| String::from_utf8(key).unwrap())
            .collect()
    }

    /// The hash as texts. Bytes that are no text show as `\x..`.
    pub fn hash(&self, key: &str) -> std::collections::BTreeMap<String, String> {
        let Some(Entry::Hash(hash)) = self.entry(key) else {
            panic!("There is no hash {key}.");
        };
        let hash = hash.into_iter();
        hash.map(|(name, value)| (name, show(&[value]))).collect()
    }

    pub fn list(&self, key: &str) -> Vec<String> {
        match self.entry(key) {
            Some(Entry::List(rows)) => rows
                .into_iter()
                .map(|row| String::from_utf8(row).unwrap())
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Closes a connection. A usual end keeps a port for some seconds, but the sweeps open thousands of connections, and a computer has not so
/// many ports. So the end is a hard one. A client that is still there must see a usual end first: a hard one in the middle of a
/// transaction lets its driver wait for the time limit.
async fn end(mut stream: TcpStream, has_left: bool) {
    if !has_left {
        let mut rest = Vec::new();
        let _ = stream.shutdown().await;
        let _ = tokio::time::timeout(Duration::from_secs(1), stream.read_to_end(&mut rest)).await;
    }
    let _ = stream.set_zero_linger();
}

/// The answers to one client. `true`: the client has left.
async fn serve(
    stream: &mut TcpStream,
    number: usize,
    state: Arc<Mutex<Inner>>,
    mut closed: watch::Receiver<u64>,
) -> bool {
    closed.mark_unchanged();
    let (input, mut output) = stream.split();
    let mut input = BufReader::new(input);
    let mut transaction = Transaction::default();
    loop {
        let words = tokio::select! {
            words = read(&mut input) => words,
            _ = closed.changed() => return false,
        };
        let Some(words) = words else {
            return true;
        };
        let (reply, is_silent) = {
            let mut inner = state.lock().unwrap();
            inner.commands.push((number, words.clone()));
            let trouble = match inner.plan.as_mut() {
                Some(plan) => plan(&words),
                None => Trouble::None,
            };
            match trouble {
                Trouble::None => (transaction.run(&mut inner.data, words), false),
                Trouble::Refuse(text) => {
                    transaction.is_refused = transaction.queue.is_some();
                    (Reply::error(text), false)
                }
                Trouble::BreakBefore => return false,
                Trouble::BreakAfter => {
                    transaction.run(&mut inner.data, words);
                    return false;
                }
                Trouble::Silence => (transaction.run(&mut inner.data, words), true),
                Trouble::After(others) => {
                    for other in others {
                        inner.data.run(&other);
                    }
                    (transaction.run(&mut inner.data, words), false)
                }
            }
        };
        if is_silent {
            continue;
        }
        let mut out = Vec::new();
        reply.write(&mut out);
        if output.write_all(&out).await.is_err() {
            return true;
        }
    }
}

impl Transaction {
    fn run(&mut self, data: &mut Data, words: Words) -> Reply {
        match (words[0].as_slice(), &mut self.queue) {
            (b"MULTI", _) => {
                self.queue = Some(Vec::new());
                Reply::Ok
            }
            (b"EXEC", queue) => {
                let queue = queue.take().expect("a transaction");
                let watched = std::mem::take(&mut self.watched);
                if std::mem::take(&mut self.is_refused) {
                    let text = "EXECABORT Transaction discarded because of previous errors.";
                    return Reply::error(text);
                }
                if watched
                    .iter()
                    .any(|(key, version)| data.version(key) != *version)
                {
                    return Reply::NoList;
                }
                Reply::List(queue.iter().map(|words| data.run(words)).collect())
            }
            (_, Some(queue)) => {
                queue.push(words);
                Reply::word("QUEUED")
            }
            (b"WATCH", None) => {
                let keys = words[1..].iter();
                self.watched
                    .extend(keys.map(|key| (key.clone(), data.version(key))));
                Reply::Ok
            }
            (b"UNWATCH", None) => {
                self.watched.clear();
                Reply::Ok
            }
            (_, None) => data.run(&words),
        }
    }
}
