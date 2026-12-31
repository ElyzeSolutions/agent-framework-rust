//! Hooks from a document.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use agent_framework_core::MiddlewareSet;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_hooks::declaration::{BindingContext, RegistryError, ToolSeamPosture};
use agent_hooks::{
    DeclarationError, HostDeclaration, HostRegistry, HostSurface, InterceptionEmitter,
    InterceptionRecord, Interceptor,
};
use serde_json::Value;

use crate::settings::{Bundle, RecordSink, Shared, bundle, no_hooks};

/// The kind of a binding that names a hook of this program.
const KIND: &str = "agent_framework.interceptor";

/// What this crate can do. A document that needs more is refused.
const CAPABILITIES: [&str; 5] = [
    "model_calls",
    "tool_calls",
    "int64_json",
    "bigint_json",
    "host_declaration",
];

type Configure = Box<dyn FnOnce(HostRegistry) -> Result<HostRegistry, RegistryError> + Send>;

/// Hooks whose settings are in a document of the contract (`agent-hooks-declaration/1.0`).
///
/// This is `create_agent_hooks_middleware_from_declaration` of the Python version. The document says which hooks run at which points,
/// how long they can think, and how their answers become one. It can only name what the program registered, so a document never loads
/// code.
///
/// ```
/// use agent_framework_agent_hooks::{DeclaredHooks, sdk};
/// use sdk::{AgentContext, HostDeclaration, Interceptor, Verdict};
///
/// struct Egress;
///
/// #[async_trait::async_trait]
/// impl Interceptor for Egress {
///     async fn intercept(&self, _: &AgentContext) -> Verdict {
///         Verdict::allow()
///     }
/// }
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let document = HostDeclaration::from_json(
///     r#"{
///         "declaration": "agent-hooks-declaration/1.0",
///         "configuration": {"posture": {"tool_seam_host_error": "terminate"}},
///         "bindings": [{"id": "egress", "kind": "agent_framework.interceptor"}]
///     }"#,
/// )?;
/// let middleware = DeclaredHooks::new(document).interceptor("egress", Egress).middleware()?;
/// # Ok(())
/// # }
/// ```
///
/// Each document must say `"tool_seam_host_error": "terminate"`: that is what this crate does when the hooks fail at a tool, and the
/// contract has another value when a document says nothing.
#[must_use = "the hooks work only when an agent has the middleware"]
pub struct DeclaredHooks {
    document: HostDeclaration,
    interceptors: Option<BTreeMap<String, Arc<dyn Interceptor>>>,
    configure: Option<Configure>,
    record_sink: Option<RecordSink>,
}

impl DeclaredHooks {
    /// The hooks of this document.
    pub fn new(document: HostDeclaration) -> Self {
        Self {
            document,
            interceptors: None,
            configure: None,
            record_sink: None,
        }
    }

    /// The hooks of the document in this file. It is read one time.
    ///
    /// # Errors
    ///
    /// The file is no document of the contract, or nobody can read it.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let document = HostDeclaration::from_path(path).map_err(refused)?;
        Ok(Self::new(document))
    }

    /// Adds a hook for the bindings of the kind `agent_framework.interceptor`. A binding finds it by its id, or by the `name` in its
    /// `config`.
    pub fn interceptor(
        self,
        name: impl Into<String>,
        interceptor: impl Interceptor + 'static,
    ) -> Self {
        self.shared_interceptor(name, Arc::new(interceptor))
    }

    /// Adds a hook that other parts of the program use too.
    pub fn shared_interceptor(
        mut self,
        name: impl Into<String>,
        interceptor: Arc<dyn Interceptor>,
    ) -> Self {
        let interceptors = self.interceptors.get_or_insert_default();
        interceptors.insert(name.into(), interceptor);
        self
    }

    /// Adds own kinds, identity providers, resolvers and redactors to the registry before the document is checked.
    pub fn configure_registry(
        mut self,
        configure: impl FnOnce(HostRegistry) -> Result<HostRegistry, RegistryError> + Send + 'static,
    ) -> Self {
        self.configure = Some(Box::new(configure));
        self
    }

    /// Gets a record of each event. See [`AgentHooks::record_sink`](crate::AgentHooks::record_sink).
    pub fn record_sink(
        mut self,
        sink: impl Fn(&InterceptionRecord) + Send + Sync + 'static,
    ) -> Self {
        self.record_sink = Some(Arc::new(sink));
        self
    }

    /// Checks the document and makes the middleware. Put it into one agent, before all other middleware.
    ///
    /// # Errors
    ///
    /// The document does not fit, it binds no hook, or the registry has a name two times. [`Error::downcast_ref`] finds the
    /// [`DeclarationError`] with the places in the document.
    pub fn middleware(self) -> Result<MiddlewareSet> {
        let capabilities = CAPABILITIES.map(str::to_owned);
        let surface = HostSurface::from_capabilities(capabilities, ToolSeamPosture::Terminate);
        let mut registry = HostRegistry::new(surface);
        if let Some(interceptors) = self.interceptors {
            let resolve = move |config: &Value, binding: &BindingContext<'_>| {
                find(&interceptors, config, binding)
            };
            let known = registry.kind(KIND, Box::new(resolve));
            registry = known.map_err(not_registered)?;
        }
        if let Some(configure) = self.configure {
            registry = configure(registry).map_err(not_registered)?;
        }
        let declared = Declared {
            document: self.document,
            registry,
            record_sink: self.record_sink,
        };
        let emitter = declared.emitter()?;
        if emitter
            .declaration()
            .is_none_or(|resolved| resolved.bindings.is_empty())
        {
            return Err(no_hooks(
                "The agent hooks require at least one binding in the declaration",
            ));
        }
        Ok(bundle(Bundle::Declared(declared)))
    }
}

/// A checked document with everything that it names.
pub(crate) struct Declared {
    document: HostDeclaration,
    registry: HostRegistry,
    record_sink: Option<RecordSink>,
}

impl Declared {
    /// A new emitter. The one of a document cannot be used again for another session.
    pub(crate) fn emitter(&self) -> Result<InterceptionEmitter> {
        let emitter = InterceptionEmitter::from_declaration(self.document.clone(), &self.registry);
        emitter.map_err(refused)
    }

    pub(crate) fn record_sink(&self) -> Option<&RecordSink> {
        self.record_sink.as_ref()
    }
}

fn refused(error: DeclarationError) -> Error {
    Error::new(ErrorKind::InvalidValue, error.to_string()).with_source(error)
}

fn not_registered(error: RegistryError) -> Error {
    Error::new(ErrorKind::InvalidValue, error.to_string()).with_source(error)
}

/// Finds the hook of a binding. The texts name only the binding: its config can hold a secret.
fn find(
    interceptors: &BTreeMap<String, Arc<dyn Interceptor>>,
    config: &Value,
    binding: &BindingContext<'_>,
) -> Result<Box<dyn Interceptor>, String> {
    let wrong = |text: &str| format!("binding {:?}: {text}", binding.id);
    let Value::Object(config) = config else {
        return Err(wrong(
            "config must be an object with an optional 'name' member",
        ));
    };
    if config.keys().any(|key| key != "name") {
        return Err(wrong("config accepts only the 'name' member"));
    }
    let name = match config.get("name") {
        None => binding.id,
        Some(Value::String(name)) => name,
        Some(_) => return Err(wrong("config.name must be a string")),
    };
    match interceptors.get(name) {
        Some(interceptor) => Ok(Box::new(Shared(Arc::clone(interceptor)))),
        None => Err(wrong("no interceptor was supplied under the name it binds")),
    }
}
