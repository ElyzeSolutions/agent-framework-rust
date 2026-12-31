//! The fake model server: it plays the scripted answers and records each request.

mod endless;
mod http;
mod mcp;
mod script;

use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{JoinHandle, sleep, spawn};
use std::time::Duration;

use serde_json::{Value, json};

pub use endless::{Answers, EndlessServer, Served};
pub use script::Script;
use script::{Played, Shared};

use crate::answer::Answer;
use crate::outcome::RequestRecord;
use crate::{Error, wire};

/// The path with which a runner tells the server that a turn starts.
const TURN_PATH: &str = "/versus/turn/";
/// No test hangs when the program under test forgets to close a connection.
const LONGEST_WAIT: Duration = Duration::from_secs(20);

/// A server on `127.0.0.1` with a free port. It stops when it goes out of scope.
#[derive(Debug)]
pub struct ModelServer {
    address: SocketAddr,
    shared: Shared,
    stopped: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
}

impl ModelServer {
    /// Starts the server.
    ///
    /// # Errors
    ///
    /// Fails when the system gives no port.
    pub fn start(script: Script) -> crate::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(Error::Server)?;
        let address = listener.local_addr().map_err(Error::Server)?;
        let shared = Shared::new(script);
        let stopped = Arc::new(AtomicBool::new(false));
        let (state, stop) = (shared.clone(), Arc::clone(&stopped));
        let accepting = spawn(move || {
            for connection in listener.incoming() {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let state = state.clone();
                if let Ok(connection) = connection {
                    spawn(move || answer_connection(connection, &state));
                }
            }
        });
        Ok(Self {
            address,
            shared,
            stopped,
            accepting: Some(accepting),
        })
    }

    /// The address without a path, for example `http://127.0.0.1:4000`. The model API is below `/v1`.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Replaces the address and the port in what a framework told about its requests, because the port changes with each run.
    pub(crate) fn hide_address(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = text.replace(&self.address.to_string(), "<server>"),
            Value::Array(entries) => entries
                .iter_mut()
                .for_each(|entry| self.hide_address(entry)),
            Value::Object(object) => {
                for (name, entry) in object {
                    if name == "server.port" && *entry == self.address.port() {
                        *entry = "<port>".into();
                    }
                    self.hide_address(entry);
                }
            }
            _ => {}
        }
    }

    /// Tells the server that a turn starts. A runner in another process sends `POST /versus/turn/<number>`.
    pub fn begin_turn(&self, turn: usize) {
        self.shared.begin_turn(turn);
    }

    /// The calls that reached the MCP servers in each turn.
    pub(crate) fn mcp_calls(&self) -> Vec<Vec<Value>> {
        self.shared.mcp_calls()
    }

    /// Waits for the open answers. Returns the requests of each turn, and the places where the program did not follow the script.
    #[must_use]
    pub fn finish(self) -> (Vec<Vec<RequestRecord>>, Vec<String>) {
        self.shared.finish(LONGEST_WAIT + Duration::from_secs(1))
    }
}

impl Drop for ModelServer {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // The listener waits for a connection, so it needs one more to see the flag.
        drop(TcpStream::connect(self.address));
        if let Some(accepting) = self.accepting.take() {
            drop(accepting.join());
        }
    }
}

/// Answers the one request of a connection. A write error means that the client is gone, and the record shows it.
fn answer_connection(mut connection: TcpStream, shared: &Shared) {
    let limits = connection
        .set_read_timeout(Some(LONGEST_WAIT))
        .and(connection.set_nodelay(true));
    let request = match limits.and_then(|()| http::read(&mut connection)) {
        Ok(Some(request)) => request,
        Ok(None) => return,
        Err(error) => {
            shared.report(format!("the server cannot read a request: {error}"));
            return;
        }
    };
    if let Some(turn) = request.path.strip_prefix(TURN_PATH) {
        let status = if let Ok(turn) = turn.parse() {
            shared.begin_turn(turn);
            200
        } else {
            400
        };
        drop(http::send(
            &mut connection,
            status,
            &answer_headers(None),
            &json!({}),
            http::After::Close,
        ));
        return;
    }
    if let Some(server) = request.path.strip_prefix(mcp::PATH) {
        let (status, body) = shared.answer_mcp(server, &request);
        drop(http::send(
            &mut connection,
            status,
            &answer_headers(None),
            &body,
            http::After::Close,
        ));
        return;
    }
    let wants_stream = request
        .body
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some(played) = shared.next_answer(&request) else {
        let message = "versus: the script has no answer for this request";
        let body = json!({"error": {"code": "script_ended", "message": message, "param": null, "type": "versus"}});
        drop(http::send(
            &mut connection,
            400,
            &answer_headers(None),
            &body,
            http::After::Close,
        ));
        return;
    };
    sleep(Duration::from_millis(played.answer.delay_ms));
    if wants_stream {
        play_stream(&mut connection, shared, &played, &request.body);
    } else {
        play_whole(&mut connection, shared, &played, &request.body);
    }
    shared.ended();
}

fn play_whole(connection: &mut TcpStream, shared: &Shared, played: &Played, request: &Value) {
    if played.answer.hold_after_events.is_some() {
        wait_for_close(connection, shared, played);
        return;
    }
    let (status, body) = wire::whole(&played.answer, played.number, request);
    let headers = answer_headers(Some(&played.answer));
    if played.answer.break_after_events.is_some() {
        drop(http::send_half(connection, status, &headers, &body));
    } else {
        drop(http::send(
            connection,
            status,
            &headers,
            &body,
            http::After::Close,
        ));
    }
}

fn play_stream(connection: &mut TcpStream, shared: &Shared, played: &Played, request: &Value) {
    let headers = answer_headers(Some(&played.answer));
    let events = match wire::stream(&played.answer, played.number, request) {
        Ok(events) => events,
        Err((status, body)) => {
            drop(http::send(
                connection,
                status,
                &headers,
                &body,
                http::After::Close,
            ));
            return;
        }
    };
    let answer = &played.answer;
    let count = answer
        .break_after_events
        .or(answer.hold_after_events)
        .unwrap_or(events.len());
    let Ok(mut body) = http::EventStream::start(connection, &headers) else {
        return;
    };
    for event in events.iter().take(count) {
        if body.send(event).is_err() {
            if answer.hold_after_events.is_some() {
                shared.client_closed(played);
            }
            return;
        }
    }
    if answer.hold_after_events.is_some() {
        wait_for_close(connection, shared, played);
    } else if answer.break_after_events.is_none() {
        drop(body.end());
    }
}

fn wait_for_close(connection: &mut TcpStream, shared: &Shared, played: &Played) {
    if http::client_closed(connection) {
        shared.client_closed(played);
    } else {
        shared.report(format!(
            "answer {} waited, but the client did not close the connection",
            played.number
        ));
    }
}

fn answer_headers(answer: Option<&Answer>) -> Vec<(String, String)> {
    answer
        .into_iter()
        .flat_map(|answer| answer.headers.clone())
        .collect()
}
