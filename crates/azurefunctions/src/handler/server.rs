//! The server that the Functions host talks to.

use std::net::Ipv4Addr;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::serve::ListenerExt as _;
use http::{Method, StatusCode};
use percent_encoding::percent_decode_str;
use tokio::net::TcpListener;

use super::AppHandler;

const PORT: &str = "FUNCTIONS_CUSTOMHANDLER_PORT";
/// The state of a conversation comes with each call. The host itself takes about 100 MB from a caller, and base64 makes it longer.
const LARGEST_CALL: usize = 256 << 20;
/// The host waits about this long for the program before it ends it.
const GRACE: Duration = Duration::from_secs(20);

impl AppHandler {
    pub(crate) async fn serve_host(self) -> Result<()> {
        let port = std::env::var(PORT).ok();
        let port = port.and_then(|port| port.trim().parse::<u16>().ok());
        let port = port.ok_or_else(|| {
            let text =
                format!("The setting {PORT} has no port: start the program with a Functions host.");
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        // Only this machine reaches the port: behind it nobody checks a key.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await;
        self.serve(listener.map_err(io)?, stopped()).await
    }

    /// Answers the calls of a host at this place until `stop` ends. Then running work has some seconds to end, and work of the
    /// scheduler that needs longer goes back to it.
    ///
    /// The place must be for the host alone. The host checks the keys of callers, and nothing behind it does so again.
    ///
    /// # Errors
    ///
    /// The place cannot be used any more.
    pub async fn serve(
        &self,
        listener: TcpListener,
        stop: impl Future<Output = ()> + Send + 'static,
    ) -> Result<()> {
        let router = Router::new().fallback(call).with_state(self.clone());
        let app = self.clone();
        let ending = async move {
            stop.await;
            // The server still answers here, so that the host gets the items back.
            app.stop(GRACE).await;
        };
        // As the Python server does. Without it, Linux can hold a small part of a stream back for 40 ms.
        let listener = listener.tap_io(|socket| {
            let _ = socket.set_nodelay(true);
        });
        axum::serve(listener, router)
            .with_graceful_shutdown(ending)
            .await
            .map_err(io)
    }
}

async fn call(State(app): State<AppHandler>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if parts.method != Method::POST {
        // The host asks `/` whether the program is there. Each answer is good.
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = parts.uri.path().trim_matches('/');
    let function = percent_decode_str(path).decode_utf8_lossy();
    let Ok(body) = to_bytes(body, LARGEST_CALL).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let (status, body) = app.invoke(&function, &body).await;
    let headers = [(CONTENT_TYPE, "application/json")];
    (status, headers, Body::from(body)).into_response()
}

fn io(error: std::io::Error) -> Error {
    Error::new(ErrorKind::Integration, "The server of the app cannot run.").with_source(error)
}

/// Ends when the host or a person stops the program.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut end) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = end.recv() => {}
                () = ctrl_c() => {}
            }
            return;
        }
    }
    ctrl_c().await;
}

async fn ctrl_c() {
    // Without the signal the program runs until somebody ends the process.
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}
