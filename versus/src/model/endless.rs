//! A model server for measurements: it answers for as long as somebody asks, and it keeps nothing.
//!
//! [`ModelServer`](super::ModelServer) records each request and follows a script with an end. That is right for a comparison, but it
//! would measure the record. This server counts the time that it needs itself, so a measurement can take it out.

use std::borrow::Cow;
use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread::{JoinHandle, spawn};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;

use super::http::{self, After};
use crate::answer::Answer;
use crate::{Error, wire};

/// A `POST` to this path starts the count again, because the runs to warm up do not count.
const START_PATH: &str = "/versus/start";

/// The answers of [`EndlessServer`].
#[derive(Debug, Clone, Default)]
pub struct Answers {
    /// The answers of one run: the first one for the question, the next one after the first result of a tool, and so on.
    pub run: Vec<Answer>,
    /// The model with this name writes summaries, and this is its answer.
    pub summary: Option<(String, Answer)>,
}

/// What the server did since the last start of the count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Served {
    /// The number of requests to the model.
    pub requests: u64,
    /// The time between the end of each request and the start of its answer.
    pub time: Duration,
}

#[derive(Debug, Default)]
struct State {
    answers: Answers,
    /// The number of the last answer. All ids of an answer have it, so no id comes twice.
    answered: AtomicUsize,
    requests: AtomicU64,
    nanoseconds: AtomicU64,
    stopped: AtomicBool,
}

/// A server on `127.0.0.1` with a free port. It stops when it goes out of scope.
#[derive(Debug)]
pub struct EndlessServer {
    address: SocketAddr,
    state: Arc<State>,
    accepting: Option<JoinHandle<()>>,
}

impl EndlessServer {
    /// Starts the server.
    ///
    /// # Errors
    ///
    /// Fails when the system gives no port.
    pub fn start(answers: Answers) -> crate::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(Error::Server)?;
        let address = listener.local_addr().map_err(Error::Server)?;
        let state = Arc::new(State {
            answers,
            ..State::default()
        });
        let shared = Arc::clone(&state);
        let accepting = spawn(move || {
            for connection in listener.incoming() {
                if shared.stopped.load(Ordering::Acquire) {
                    break;
                }
                let state = Arc::clone(&shared);
                if let Ok(connection) = connection {
                    // An error means that the client is gone.
                    spawn(move || drop(answer_connection(connection, &state)));
                }
            }
        });
        Ok(Self {
            address,
            state,
            accepting: Some(accepting),
        })
    }

    /// The address without a path. The model API is below `/v1`.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// The count since the last `POST /versus/start`.
    #[must_use]
    pub fn served(&self) -> Served {
        Served {
            requests: self.state.requests.load(Ordering::Acquire),
            time: Duration::from_nanos(self.state.nanoseconds.load(Ordering::Acquire)),
        }
    }
}

impl Drop for EndlessServer {
    fn drop(&mut self) {
        self.state.stopped.store(true, Ordering::Release);
        // The listener waits for a connection, so it needs one more to see the flag.
        drop(TcpStream::connect(self.address));
        if let Some(accepting) = self.accepting.take() {
            drop(accepting.join());
        }
    }
}

/// Answers all requests of a connection, because a client keeps its connections.
fn answer_connection(mut connection: TcpStream, state: &State) -> std::io::Result<()> {
    connection.set_nodelay(true)?;
    while let Some(request) = http::read_text(&mut connection)? {
        let start = Instant::now();
        if request.path == START_PATH {
            state.requests.store(0, Ordering::Release);
            state.nanoseconds.store(0, Ordering::Release);
            http::send(&mut connection, 200, &[], &json!({}), After::Keep)?;
            continue;
        }
        let asked: Asked<'_> = serde_json::from_slice(&request.body)?;
        let number = state.answered.fetch_add(1, Ordering::AcqRel) + 1;
        let Some(answer) = state.answers.of(&asked) else {
            let error =
                json!({"error": {"message": "versus: no answer for this number of results"}});
            http::send(&mut connection, 400, &[], &error, After::Keep)?;
            continue;
        };
        let count = |start: Instant| {
            let time = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
            state.nanoseconds.fetch_add(time, Ordering::AcqRel);
            state.requests.fetch_add(1, Ordering::AcqRel);
        };
        let repeated = json!({"model": asked.model});
        if !asked.stream {
            let (status, body) = wire::whole(answer, number, &repeated);
            count(start);
            http::send(&mut connection, status, &[], &body, After::Keep)?;
            continue;
        }
        let (status, events) = match wire::stream(answer, number, &repeated) {
            Ok(events) => (200, events),
            Err((status, body)) => (status, vec![body]),
        };
        let events: Vec<Vec<u8>> = events.iter().map(http::event).collect();
        count(start);
        let kind = "text/event-stream; charset=utf-8";
        http::start_chunks(&mut connection, status, kind, &[], After::Keep)?;
        for event in &events {
            // Each event goes out alone, as a model writes.
            connection.write_all(event)?;
        }
        connection.write_all(http::LAST_CHUNK)?;
    }
    Ok(())
}

/// The few fields of a request that choose the answer. The others are skipped, so that a long conversation stays cheap here.
#[derive(Deserialize)]
struct Asked<'a> {
    #[serde(borrow, default)]
    model: Cow<'a, str>,
    #[serde(default)]
    stream: bool,
    #[serde(borrow, default)]
    input: Vec<Input<'a>>,
}

#[derive(Deserialize)]
struct Input<'a> {
    #[serde(borrow, rename = "type", default)]
    kind: Cow<'a, str>,
    #[serde(borrow, default)]
    role: Cow<'a, str>,
}

impl Answers {
    fn of(&self, asked: &Asked<'_>) -> Option<&Answer> {
        if let Some((model, answer)) = &self.summary
            && *model == asked.model
        {
            return Some(answer);
        }
        let newest = asked.input.iter().rev();
        let results = newest
            .take_while(|item| item.role != "user")
            .filter(|item| item.kind == "function_call_output");
        self.run.get(results.count())
    }
}
