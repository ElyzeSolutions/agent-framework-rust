//! Listens and answers until somebody stops it. The server with the entities and the one in front of other servers use it.

use std::io::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, Result};
use axum::Router;
use axum::serve::ListenerExt as _;
use tokio::net::TcpListener;
use tracing::Dispatch;
use tracing_subscriber::layer::SubscriberExt as _;

use crate::access::Access;
use crate::browser;
use crate::trace::TraceLayer;

/// How long open requests can go on after the server was stopped.
const GRACE: Duration = Duration::from_secs(5);

/// Where a server listens.
#[derive(Debug)]
pub(crate) struct Place {
    pub access: Arc<Access>,
    pub port: u16,
    pub opens_browser: bool,
}

impl Place {
    /// Checks the address and the port of a server.
    pub(crate) fn check(host: &str, port: u16) -> Result<()> {
        let wrong = |text: &str| Err(Error::new(ErrorKind::InvalidValue, text));
        let is_name = |letter: char| letter.is_ascii_alphanumeric() || ".-".contains(letter);
        let is_address = without_brackets(host).parse::<std::net::IpAddr>().is_ok();
        if !is_address && (host.is_empty() || !host.chars().all(is_name)) {
            let text =
                format!("Invalid host: {host}. Must be localhost, IP address, or valid hostname");
            return wrong(&text);
        }
        if port == 0 {
            return wrong("Invalid port: 0. Must be integer between 1 and 65535");
        }
        Ok(())
    }

    /// The address for a browser.
    pub(crate) fn address(&self) -> String {
        let host = without_brackets(self.access.host());
        let host = match host {
            // The server listens on all addresses, and a browser needs one.
            "0.0.0.0" | "::" => "localhost".to_owned(),
            _ if host.contains(':') => format!("[{host}]"),
            _ => host.to_owned(),
        };
        format!("http://{host}:{}", self.port)
    }

    pub(crate) async fn bind(&self) -> Result<TcpListener> {
        let host = without_brackets(self.access.host());
        let listener = TcpListener::bind((host, self.port)).await;
        listener.map_err(|error| {
            let text = format!("The server cannot listen on {host}:{}.", self.port);
            Error::new(ErrorKind::Other, text).with_source(error)
        })
    }

    /// Answers until the token is stopped. At this moment it also calls `ending`, so open answers can come to their end.
    pub(crate) async fn serve(
        &self,
        listener: TcpListener,
        router: Router,
        stop: StopToken,
        ending: impl Fn(),
    ) -> Result<()> {
        if !tracing::dispatcher::has_been_set() {
            let subscriber = tracing_subscriber::registry().with(TraceLayer);
            // Another thread can win. Then its subscriber counts.
            let _ = tracing::subscriber::set_global_default(subscriber);
        }
        let shows_traces = |all: &Dispatch| all.downcast_ref::<TraceLayer>().is_some();
        if !tracing::dispatcher::get_default(shows_traces) {
            tracing::warn!(
                "the subscriber of the program has no `TraceLayer`, so the screen shows no traces"
            );
        }
        self.show_token();
        // Safe in a log: `address` is the place of this server, without the token.
        tracing::info!(address = self.address(), "the server is ready");
        if self.opens_browser {
            browser::open(&self.address());
        }
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        let wait = stop.clone();
        // As the Python server does. Without it, Linux can hold a small part of a stream back for 40 ms.
        let listener = listener.tap_io(|socket| {
            let _ = socket.set_nodelay(true);
        });
        let server = axum::serve(listener, service).with_graceful_shutdown(async move {
            wait.stopped().await;
        });
        let late = async {
            stop.stopped().await;
            ending();
            tokio::time::sleep(GRACE).await;
        };
        let served = tokio::select! {
            served = async { server.await } => served,
            () = late => Ok(()),
        };
        served.map_err(|error| {
            let text = "The server stopped because of an error.";
            Error::new(ErrorKind::Other, text).with_source(error)
        })
    }

    fn show_token(&self) {
        if let Some(token) = self.access.token().filter(|_| self.access.is_new_token()) {
            // Without a terminal nobody can read it.
            let _ = writeln!(
                std::io::stderr(),
                "DevUI needs a token on {}\nToken: {}\nSet DEVUI_AUTH_TOKEN to keep one token.",
                self.address(),
                token.expose()
            );
        }
    }
}

fn without_brackets(host: &str) -> &str {
    let inner = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));
    inner.unwrap_or(host)
}
