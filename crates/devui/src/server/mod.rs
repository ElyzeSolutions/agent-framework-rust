//! The server with all routes of the screen.

pub(crate) mod assets;
pub(crate) mod body;
mod builder;
mod conversations;
mod deployments;
mod entities;
mod proxied;
mod responses;
mod router;
mod serve;

use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_hosting::web::WebLimits;
use http::StatusCode;
use serde_json::{Value, json};

pub use builder::DevUi;
pub use serve::Server;

use crate::access::Access;
use crate::deploy::Deployments;
use crate::proxy::OpenAiProxy;
use crate::refusal::{Answer, Refusal};
use crate::run::Runner;

/// Who sits at the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Mode {
    /// A developer: errors come with their texts, and entities can be loaded again and deployed.
    #[default]
    Developer,
    /// A person who only talks to the agents. All who have the token share the conversations: DevUI does not know who asks.
    User,
}

impl Mode {
    /// The word for the screen.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Developer => "developer",
            Self::User => "user",
        }
    }
}

/// What all routes share.
#[derive(Debug)]
pub(crate) struct Site {
    pub runner: Arc<Runner>,
    pub access: Arc<Access>,
    pub mode: Mode,
    pub proxy: Option<OpenAiProxy>,
    pub deployments: Deployments,
    pub limits: WebLimits,
    pub has_screen: bool,
}

type Shared = axum::extract::State<Arc<Site>>;

impl Site {
    /// Refuses a feature that only a developer has.
    fn developer(&self, feature: &str) -> Answer<()> {
        if self.mode == Mode::Developer {
            return Ok(());
        }
        let detail = json!({
            "error": {
                "message": format!("Access denied: {feature} requires developer mode"),
                "type": "permission_denied",
                "code": "developer_mode_required",
                "current_mode": self.mode.as_str(),
            },
        });
        Err(Refusal::detail(StatusCode::FORBIDDEN, detail))
    }

    fn health(&self) -> Value {
        json!({
            "status": "healthy",
            "entities_count": self.runner.registry.list().len(),
            "framework": "agent_framework",
        })
    }

    fn meta(&self) -> Value {
        json!({
            "ui_mode": self.mode.as_str(),
            "version": env!("CARGO_PKG_VERSION"),
            "framework": "agent_framework",
            // The screen has own texts only for `dotnet`.
            "runtime": "rust",
            "capabilities": {
                "instrumentation": Telemetry::process().is_on(),
                "openai_proxy": self.proxy.is_some(),
                "deployment": true,
            },
            "auth_required": self.access.token().is_some(),
        })
    }
}
