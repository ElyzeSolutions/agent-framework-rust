//! The connections to one server.
//!
//! All commands share one connection, and the driver sends them side by side. A transaction that reads before it writes needs a
//! connection for itself, because `WATCH` belongs to the connection. [`Own`] is one.

mod change;
mod own;

use std::fmt;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use agent_framework_transport::BearerToken;
use agent_framework_types::{Error, ErrorKind, Result};
use redis::aio::{ConnectionLike, MultiplexedConnection};
use redis::{
    AsyncConnectionConfig, Client, Cmd, ConnectionAddr, ConnectionInfo, FromRedisValue, Pipeline,
    ProtocolVersion, RedisFuture, RedisResult, Value,
};
use tokio::sync::Mutex;

use crate::RedisSettings;
use crate::error::{Failure, not_opened, wrong};
pub(crate) use own::Own;

/// A connection opens in this time, or never. The driver has 1 second, which is short for TLS over a long way.
const OPEN: Duration = Duration::from_secs(10);
/// The driver has half a second. A search in many records can need more.
const ANSWER: Duration = Duration::from_secs(60);

/// The connections to one Redis or Valkey server.
///
/// It opens a connection with the first command, and a new one when the old one is lost. A clone uses the same connections, so give a
/// clone to each store on this server.
///
/// ```no_run
/// use agent_framework_redis::{RedisConnection, RedisHistory, RedisSettings};
///
/// # fn run() -> agent_framework_types::Result<()> {
/// let connection = RedisConnection::new(&RedisSettings::from_environment()?)?;
/// let history = RedisHistory::builder(connection).application_id("shop").build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct RedisConnection(Arc<Inner>);

struct Inner {
    address: ConnectionInfo,
    token: Option<Arc<dyn BearerToken>>,
    limit: Duration,
    /// The connection for all, with its number.
    shared: Mutex<(u64, Option<MultiplexedConnection>)>,
    /// Connections for transactions that nobody uses now.
    spare: std::sync::Mutex<Vec<MultiplexedConnection>>,
}

impl RedisConnection {
    /// The server of these settings, with the password in the address or without a password.
    ///
    /// # Errors
    ///
    /// The address is not valid.
    pub fn new(settings: &RedisSettings) -> Result<Self> {
        Ok(Self::to(settings.read()?, None))
    }

    /// Logs in with a token, for example one of Microsoft Entra ID for Azure Managed Redis. Each new connection asks for a token. The
    /// server closes a connection when its token is old, and then a new one opens.
    ///
    /// The address holds the user, which is the object id for Azure: `rediss://<object id>@cache.example.com:10000`.
    ///
    /// # Errors
    ///
    /// The address is missing or not valid, or it holds a password.
    pub fn with_token(settings: &RedisSettings, token: impl BearerToken + 'static) -> Result<Self> {
        if settings.url.is_none() {
            let text = "A login with a token needs the url with the host of the server.";
            return Err(Error::new(ErrorKind::SettingNotFound, text));
        }
        let address = settings.read()?;
        if address.redis_settings().password().is_some() {
            return wrong("A password in the url and a token are mutually exclusive.");
        }
        Ok(Self::to(address, Some(Arc::new(token))))
    }

    /// Connects as this client of the driver does. For what the address cannot say, such as a certificate.
    #[must_use]
    pub fn with_client(client: &Client) -> Self {
        Self::to(client.get_connection_info().clone(), None)
    }

    fn to(address: ConnectionInfo, token: Option<Arc<dyn BearerToken>>) -> Self {
        if matches!(address.addr(), ConnectionAddr::TcpTls { .. })
            && rustls::crypto::CryptoProvider::get_default().is_none()
        {
            // When another thread was faster, its choice is as good.
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        }
        Self(Arc::new(Inner {
            address,
            token,
            limit: ANSWER,
            shared: Mutex::default(),
            spare: std::sync::Mutex::default(),
        }))
    }

    /// Sets how long one command can take. Without it: 60 seconds. The result has its own connections.
    #[must_use]
    pub fn time_limit(self, limit: Duration) -> Self {
        Self(Arc::new(Inner {
            address: self.0.address.clone(),
            token: self.0.token.clone(),
            limit,
            shared: Mutex::default(),
            spare: std::sync::Mutex::default(),
        }))
    }

    /// The number of the database.
    pub(crate) fn database(&self) -> i64 {
        self.0.address.redis_settings().db()
    }

    /// True for the older form of answers. The driver changes the form of a search with the newer one.
    pub(crate) fn is_resp2(&self) -> bool {
        matches!(
            self.0.address.redis_settings().protocol(),
            ProtocolVersion::RESP2
        )
    }

    async fn open(&self) -> Result<MultiplexedConnection, Failure> {
        let mut address = self.0.address.clone();
        if let Some(token) = &self.0.token {
            let token = token.token().await.map_err(Failure::Token)?;
            let login = address.redis_settings().clone().set_password(token);
            address = address.set_redis_settings(login);
        }
        let config = AsyncConnectionConfig::new()
            .set_connection_timeout(Some(OPEN))
            .set_response_timeout(Some(self.0.limit));
        // The driver does not set it. Without it, the system can hold a small request back for 40 ms, until the server confirms the one
        // before.
        let tcp = address.tcp_settings().clone().set_nodelay(true);
        let client = Client::open(address.set_tcp_settings(tcp))?;
        let connection = client.get_multiplexed_async_connection_with_config(&config);
        connection.await.map_err(not_opened)
    }

    /// The connection for all, with its number. `true`: it is new.
    async fn shared(&self) -> Result<(MultiplexedConnection, u64, bool), Failure> {
        // Who waits here gets the connection that somebody else opens now.
        let mut shared = self.0.shared.lock().await;
        if let (number, Some(connection)) = &*shared {
            return Ok((connection.clone(), *number, false));
        }
        let connection = self.open().await?;
        let number = shared.0 + 1;
        *shared = (number, Some(connection.clone()));
        Ok((connection, number, true))
    }

    /// The next command opens a new connection. Commands that wait for an answer of this one can still get it.
    async fn forget(&self, number: u64) {
        let mut shared = self.0.shared.lock().await;
        if shared.0 == number {
            shared.1 = None;
        }
    }

    /// Sends something that can be sent again: it reads, or nobody else writes the same keys. For other changes there is
    /// [`change`](Self::change).
    ///
    /// A server closes a connection that is not in use for a while. That shows only with the next command, so this command goes over a
    /// new connection then.
    pub(crate) async fn ask<T: FromRedisValue>(&self, request: &impl Ask) -> Result<T, Failure> {
        let mut is_second = false;
        loop {
            let (mut connection, number, is_new) = self.shared().await?;
            let error = match request.ask(&mut connection).await {
                Ok(answer) => return Ok(answer),
                Err(error) => Failure::Redis(error),
            };
            let is_broken = error.is_broken();
            if is_broken || error.is_timeout() {
                self.forget(number).await;
            }
            if is_new || is_second || !is_broken {
                return Err(error);
            }
            is_second = true;
        }
    }

    fn spare(&self) -> std::sync::MutexGuard<'_, Vec<MultiplexedConnection>> {
        // Nothing can stop in the middle of a change of this list.
        self.0.spare.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One command or several.
pub(crate) trait Ask: Sync {
    fn ask<T: FromRedisValue>(
        &self,
        connection: &mut MultiplexedConnection,
    ) -> impl Future<Output = RedisResult<T>> + Send;
}

impl Ask for Cmd {
    fn ask<T: FromRedisValue>(
        &self,
        connection: &mut MultiplexedConnection,
    ) -> impl Future<Output = RedisResult<T>> + Send {
        self.query_async(connection)
    }
}

impl Ask for Pipeline {
    async fn ask<T: FromRedisValue>(
        &self,
        connection: &mut MultiplexedConnection,
    ) -> RedisResult<T> {
        self.query_async(&mut Plain(connection)).await
    }
}

/// Gives the error of a refused `EXEC` as it is. The driver only says that it cannot read the answer then.
struct Plain<'a>(&'a mut MultiplexedConnection);

impl ConnectionLike for Plain<'_> {
    fn req_packed_command<'a>(&'a mut self, command: &'a Cmd) -> RedisFuture<'a, Value> {
        self.0.req_packed_command(command)
    }

    fn req_packed_commands<'a>(
        &'a mut self,
        pipeline: &'a Pipeline,
        offset: usize,
        count: usize,
    ) -> RedisFuture<'a, Vec<Value>> {
        Box::pin(async move {
            let answers = self.0.req_packed_commands(pipeline, offset, count).await?;
            let read = |answer| match answer {
                Value::ServerError(_) => Value::extract_error(answer),
                answer => Ok(answer),
            };
            answers.into_iter().map(read).collect()
        })
    }

    fn get_db(&self) -> i64 {
        self.0.get_db()
    }
}

impl fmt::Debug for RedisConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisConnection")
            .field("address", &self.0.address.addr().to_string())
            .field("database", &self.database())
            .finish_non_exhaustive()
    }
}
