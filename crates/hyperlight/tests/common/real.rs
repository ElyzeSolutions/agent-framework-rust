//! Real virtual machines. `HYPERLIGHT_GUEST` is the path of the file `python-sandbox.aot`.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use agent_framework_hyperlight::{Sandboxes, WasmRuntime};

/// The feature `wasm` needs the guest for its tests, and nothing else takes its place.
pub fn sandboxes() -> Sandboxes {
    let guest = std::env::var_os("HYPERLIGHT_GUEST");
    let guest = guest.expect("HYPERLIGHT_GUEST is the path of the file `python-sandbox.aot`");
    Sandboxes::new(Arc::new(WasmRuntime::new(guest)))
}

/// A server on this computer. No test goes to the internet.
pub struct Server {
    pub address: SocketAddr,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// Answers each request with `pong`, after this pause.
    pub fn start(pause: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = Arc::clone(&lines);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                seen.lock().unwrap().push(String::new());
                let mut request = [0; 4096];
                let length = stream.read(&mut request).unwrap_or_default();
                let text = String::from_utf8_lossy(&request[..length]);
                let line = text.lines().next().unwrap_or_default().to_owned();
                *seen.lock().unwrap().last_mut().unwrap() = line;
                thread::sleep(pause);
                let answer =
                    "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npong";
                // The reader can be gone.
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        Self { address, lines }
    }

    /// The first line of each request. It is empty when somebody only came.
    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }
}
