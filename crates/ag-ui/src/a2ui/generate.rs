//! The tool that the model of the agent calls for a surface, and what one run knows about its surfaces.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{AgentResponseUpdate, JsonMap, Message};
use agent_framework_core::{
    ChatContext, Delivery, Emitter, Middleware, RunRequest, Tool, ToolContext, ToolError, from_fn,
};
use serde_json::{Value, json};

use super::design::Design;
use super::history::for_designer;
use super::prompt::{self, Edit};
use super::surface::{self, NewSurface};
use super::{A2ui, A2uiContext};

/// The most turns of the model that ask for a surface. A model that never stops to ask must still give an answer.
pub(super) const MAX_TURNS: u32 = 8;

/// Marks the tool, so the server knows an agent with surfaces also behind other agents.
const MARK: &str = "a2ui_surfaces";

/// One run.
pub(super) struct Surfaces {
    pub(super) settings: A2ui,
    pub(super) context: A2uiContext,
    /// The updates of the run. The surface goes there while it arrives.
    pub(super) out: Emitter<AgentResponseUpdate>,
    /// How the designer gets its answers. It is as the caller wants the ones of the agent.
    pub(super) delivery: Delivery,
    seen: Mutex<Seen>,
}

struct Seen {
    /// The conversation that the model read last.
    conversation: Vec<Message>,
    /// The surfaces of this run. The conversation does not have them when the service keeps it.
    results: Vec<String>,
    /// The number of the last model call.
    turn: u32,
    /// The last model call that asked for a surface.
    last_turn: Option<u32>,
    /// The model calls that asked for a surface.
    turns: u32,
}

impl Surfaces {
    pub(super) fn new(
        settings: A2ui,
        context: A2uiContext,
        out: Emitter<AgentResponseUpdate>,
        request: &RunRequest,
    ) -> Arc<Self> {
        let seen = Seen {
            conversation: request.input.clone(),
            results: Vec::new(),
            turn: 0,
            last_turn: None,
            turns: 0,
        };
        Arc::new(Self {
            settings,
            context,
            out,
            delivery: request.delivery,
            seen: Mutex::new(seen),
        })
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remembers what the model reads. A surface can change one from before, and its designer must know what the person wants.
    pub(super) fn listen(self: &Arc<Self>) -> impl Middleware<ChatContext> + 'static {
        let surfaces = Arc::clone(self);
        from_fn(move |context: &mut ChatContext, next| {
            surfaces.remember(context);
            Box::pin(async move { next.run(context).await })
        })
    }

    fn remember(&self, context: &ChatContext) {
        let request = &context.request;
        let mut seen = self.seen();
        seen.turn = seen.turn.saturating_add(1);
        // With an id, the service knows the rest of the conversation, and the request has only its end.
        if request.options.conversation_id.is_none() {
            seen.conversation = request.messages.visible().cloned().collect();
        }
    }

    /// The tool of this run. It works alone: it must not paint a surface when a tool before it stops the run.
    pub(super) fn tool(self: &Arc<Self>) -> Tool {
        let surfaces = Arc::clone(self);
        let run = move |arguments: JsonMap, context: ToolContext| {
            let surfaces = Arc::clone(&surfaces);
            async move { surfaces.generate(&arguments, &context).await }
        };
        declare(&self.settings, run)
    }

    async fn generate(
        &self,
        arguments: &JsonMap,
        context: &ToolContext,
    ) -> Result<String, ToolError> {
        if context.control.is_ending() {
            let text = "The run ended before this surface was made.";
            return Err(ToolError::Refused(text.to_owned()));
        }
        self.count_turn(context);
        let text = |name: &str| {
            let value = arguments.get(name).and_then(Value::as_str);
            value.filter(|text| !text.is_empty())
        };
        let target = text("target_surface_id");
        let (conversation, results) = {
            let seen = self.seen();
            let mut results: Vec<String> = seen.results.iter().rev().cloned().collect();
            results.extend(surface::results(&seen.conversation));
            (for_designer(&seen.conversation), results)
        };
        let old = match (text("intent"), target) {
            (Some("update"), Some(id)) => {
                let Some(old) = surface::find(results.into_iter(), id) else {
                    return Ok(surface::write_error(&format!(
                        "intent='update' requested target_surface_id='{id}' but no prior render of that surface was found in conversation history"
                    )));
                };
                Some((id, old))
            }
            _ => None,
        };
        let edit = old.as_ref().map(|(id, surface)| Edit {
            id,
            surface,
            changes: text("changes"),
        });
        let settings = &self.settings;
        let design = Design {
            settings,
            prompt: prompt::write(&settings.guidelines, self.context.prompt(), edit.as_ref()),
            conversation,
            catalog: settings.catalog_for(&self.context),
            out: &self.out,
            delivery: self.delivery,
            context,
        };
        let designed = match design.run().await.map_err(ToolError::Abort)? {
            Ok(designed) => designed,
            Err(text) => return Ok(text),
        };
        // The model never chooses the catalog, and it cannot move a change to another surface.
        let old_catalog = old.as_ref().and_then(|(_, old)| old.catalog_id.clone());
        let catalog_id = old_catalog.unwrap_or_else(|| settings.catalog_id_for(&self.context));
        let new_id = designed.id.as_deref().unwrap_or(&settings.surface_id);
        let surface = NewSurface {
            id: old.as_ref().map_or(new_id, |(id, _)| id),
            catalog_id: &catalog_id,
            components: &designed.components,
            data: &designed.data,
            is_update: old.is_some(),
        };
        let result = surface.write();
        self.seen().results.push(result.clone());
        Ok(result)
    }

    /// Calls of one answer are one turn. After the last turn the model must answer. In a workflow nobody sees the answers of the
    /// models, so there each call is a turn.
    fn count_turn(&self, context: &ToolContext) {
        let mut seen = self.seen();
        if seen.turn == 0 || seen.last_turn != Some(seen.turn) {
            seen.last_turn = Some(seen.turn);
            seen.turns += 1;
        }
        if seen.turns >= MAX_TURNS {
            context.tools.remove(&[&self.settings.tool_name]);
            context.control.answer_now();
        }
    }
}

fn declare<F, B>(settings: &A2ui, run: F) -> Tool
where
    F: Fn(JsonMap, ToolContext) -> B + Send + Sync + 'static,
    B: Future<Output = Result<String, ToolError>> + Send + 'static,
{
    let schema = json!({
        "type": "object",
        "properties": {
            "intent": {
                "type": "string",
                "description": "'create' to render a new surface; 'update' to modify a surface previously rendered in this conversation. Defaults to 'create'.",
            },
            "target_surface_id": {
                "type": "string",
                "description": "Required when intent='update'. The surface id of the prior render to modify.",
            },
            "changes": {
                "type": "string",
                "description": "Optional natural-language description of the changes to apply when intent='update'.",
            },
        },
    });
    Tool::with_schema(&settings.tool_name, &settings.tool_description, schema, run)
        .exclusive()
        // The person sees the surface now, also when a call beside it waits for the screen.
        .immediate()
        .with_property(MARK, true)
}

/// The tool for a list of tools. It works only in a run.
pub(super) fn listed_tool(settings: &A2ui) -> Tool {
    declare(settings, |_, _| async {
        let text = "This tool works only in a run of its agent.";
        Err(ToolError::message(text))
    })
}

/// Does an agent with these tools make surfaces?
pub(crate) fn has_surfaces(tools: &[Tool]) -> bool {
    let mut tools = tools.iter();
    tools.any(|tool| tool.spec().additional_properties.contains_key(MARK))
}
