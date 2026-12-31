//! What a program sets for surfaces.

use std::fmt;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use agent_framework_core::ChatClient;
use agent_framework_core::types::JsonMap;
use serde::Serialize;

use super::catalog::Catalog;
use super::surface::{BASIC_CATALOG, DEFAULT_SURFACE};
use super::{A2uiContext, A2uiGuidelines, A2uiProblem};

/// The name of the tool that the model calls for a surface.
pub(super) const GENERATE: &str = "generate_a2ui";
/// The name of the tool with the surface itself. A client paints it while its arguments arrive.
pub(super) const RENDER: &str = "render_a2ui";

const DESCRIPTION: &str = "Generate or update a dynamic A2UI surface based on the conversation. A secondary LLM designs the UI components and data. Use intent='create' (default) when the user requests new visual content (cards, forms, lists, dashboards, comparisons, etc.). Use intent='update' with target_surface_id to modify a surface you previously rendered (e.g. 'change the second card's price', 'add a Buy button', 'use red instead of blue').";

type OnAttempt = Arc<dyn Fn(&A2uiAttempt) + Send + Sync>;

/// One try to make a surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct A2uiAttempt {
    /// 1, 2, 3 ... for one surface.
    #[serde(rename = "attempt")]
    pub number: u32,
    /// The surface is right.
    #[serde(rename = "ok")]
    pub is_right: bool,
    /// What is wrong.
    #[serde(rename = "errors")]
    pub problems: Vec<A2uiProblem>,
}

/// Surfaces that a model designs: cards, forms and lists of a client that knows A2UI.
///
/// The agent gets a tool. When its model calls it, a second model writes the surface, and the client paints it while it arrives.
/// The surface is checked, and the second model can correct its mistakes.
///
/// Use it with [`AgUiOptions::a2ui`](crate::AgUiOptions::a2ui), so each request can ask for it, or put it around an agent with
/// [`A2uiAgent`](crate::A2uiAgent).
///
/// ```
/// use std::sync::Arc;
///
/// use agent_framework_ag_ui::{A2ui, AgUiOptions};
/// use agent_framework_core::ChatClient;
///
/// fn options(designer: Arc<dyn ChatClient>) -> AgUiOptions {
///     AgUiOptions::new().a2ui(A2ui::new(designer).surface_id("main"))
/// }
/// ```
#[derive(Clone)]
#[must_use]
pub struct A2ui {
    pub(super) designer: Arc<dyn ChatClient>,
    pub(super) guidelines: A2uiGuidelines,
    pub(super) context: A2uiContext,
    pub(super) catalog: Option<JsonMap>,
    pub(super) catalog_id: Option<String>,
    pub(super) surface_id: String,
    pub(super) tool_name: String,
    pub(super) tool_description: String,
    pub(super) client_tool: String,
    pub(super) attempts: u32,
    on_attempt: Option<OnAttempt>,
}

/// Shows no client.
impl fmt::Debug for A2ui {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("A2ui")
            .field("tool_name", &self.tool_name)
            .field("surface_id", &self.surface_id)
            .field("catalog_id", &self.catalog_id)
            .field("attempts", &self.attempts)
            .finish_non_exhaustive()
    }
}

impl A2ui {
    /// Surfaces of this model. It can be the model of the agent or another one.
    pub fn new(designer: Arc<dyn ChatClient>) -> Self {
        Self {
            designer,
            guidelines: A2uiGuidelines::default(),
            context: A2uiContext::default(),
            catalog: None,
            catalog_id: None,
            surface_id: DEFAULT_SURFACE.to_owned(),
            tool_name: GENERATE.to_owned(),
            tool_description: DESCRIPTION.to_owned(),
            client_tool: RENDER.to_owned(),
            attempts: 3,
            on_attempt: None,
        }
    }

    /// The rules for the model.
    pub fn guidelines(mut self, guidelines: A2uiGuidelines) -> Self {
        self.guidelines = guidelines;
        self
    }

    /// The components of the client, for runs that do not bring their own.
    pub fn context(mut self, context: A2uiContext) -> Self {
        self.context = context;
        self
    }

    /// The catalog against which each surface is checked. Without it, the one of the client counts.
    ///
    /// See [`check_a2ui_components`](crate::check_a2ui_components) for its form.
    pub fn catalog(mut self, catalog: JsonMap) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// The id of the catalog of a new surface. Without it, the one of the client counts, and then the basic catalog of A2UI.
    pub fn catalog_id(mut self, id: impl Into<String>) -> Self {
        self.catalog_id = filled(id);
        self
    }

    /// The id of a new surface when the model gives none.
    pub fn surface_id(mut self, id: impl Into<String>) -> Self {
        self.surface_id = filled(id).unwrap_or_else(|| DEFAULT_SURFACE.to_owned());
        self
    }

    /// The name of the tool for the model of the agent. The default is `generate_a2ui`.
    pub fn tool_name(mut self, name: impl Into<String>) -> Self {
        self.tool_name = filled(name).unwrap_or_else(|| GENERATE.to_owned());
        self
    }

    /// The description of the tool for the model of the agent.
    pub fn tool_description(mut self, description: impl Into<String>) -> Self {
        self.tool_description = filled(description).unwrap_or_else(|| DESCRIPTION.to_owned());
        self
    }

    /// The tool of the client for surfaces. The model of the agent does not get it, because the tool of the server takes its place.
    /// The default is `render_a2ui`, and a request can name another one.
    pub fn client_tool(mut self, name: impl Into<String>) -> Self {
        self.client_tool = filled(name).unwrap_or_else(|| RENDER.to_owned());
        self
    }

    /// The most tries for one surface. The default is 3.
    pub const fn attempts(mut self, limit: NonZeroU32) -> Self {
        self.attempts = limit.get();
        self
    }

    /// Hears about each try, for example for a measurement.
    pub fn on_attempt(mut self, hear: impl Fn(&A2uiAttempt) + Send + Sync + 'static) -> Self {
        self.on_attempt = Some(Arc::new(hear));
        self
    }

    /// Tells the program about a try. A panic of its function does not end the run: the person sees the surface already.
    pub(super) fn tell(&self, attempt: &A2uiAttempt) {
        let Some(hear) = &self.on_attempt else {
            return;
        };
        if catch_unwind(AssertUnwindSafe(|| hear(attempt))).is_err() {
            tracing::warn!("the function that hears about A2UI attempts panicked");
        }
    }

    /// The catalog for the check. The one of the server wins over the one of the client.
    pub(super) fn catalog_for(&self, context: &A2uiContext) -> Option<Catalog> {
        match &self.catalog {
            Some(catalog) => Catalog::read(catalog),
            None => context.catalog(),
        }
    }

    pub(super) fn catalog_id_for(&self, context: &A2uiContext) -> String {
        let id = self.catalog_id.clone().or_else(|| context.catalog_id());
        id.unwrap_or_else(|| BASIC_CATALOG.to_owned())
    }
}

/// An empty text is no text. A tool without a name helps nobody.
fn filled(text: impl Into<String>) -> Option<String> {
    Some(text.into()).filter(|text| !text.is_empty())
}
