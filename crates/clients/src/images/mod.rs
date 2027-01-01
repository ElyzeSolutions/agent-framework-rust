//! Gives every model a tool for images.

mod options;
mod round;
mod tools;
mod view;

use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, CumulativeUsageProjector, Message, Result, Role,
};
use agent_framework_core::{
    AllowedTools, ChatClient, ChatOptions, ChatRequest, ChatStream, ClientInfo, Delivery, Emitter,
    ModelCallInfo, Tool, ToolChoice, ToolMode, ToolRunner,
};
use agent_framework_media::image::{ImageGenerator, ImageRequest};

use crate::same::same_as_next;
use options::take_options;
use round::Round;
use tools::Workshop;
pub use view::ImageView;
use view::View;

type Change = dyn Fn(&mut ImageRequest, &ModelCallInfo) + Send + Sync;

/// Makes the images that a model asks for with an [`ImageGenerator`].
///
/// The program gives its agent the image tool of a service, for example `ImageGeneration` of the OpenAI client, and this client puts
/// functions in its place. So the tool works with every model that can call functions. The reader sees the same contents as with the tool
/// of a service: `image_generation_tool_call`, and then `image_generation_tool_result` with the image. The functions stay hidden.
///
/// The model works with the names of the images: `[image:...]`. With [`ImageView`] the program chooses which images it also sees.
///
/// When the model asks only for images, this client makes them and asks the model again. One request makes at most ten calls, see
/// [`limit`](Self::limit). An image that fails is no error of the request: the model reads that it failed.
///
/// The values of the run, for example its headers, are for the model. They do not go to the image service, see
/// [`change_request`](Self::change_request).
pub struct ImageGeneratingClient {
    next: Arc<dyn ChatClient>,
    images: Arc<dyn ImageGenerator>,
    view: ImageView,
    limit: usize,
    change: Option<Arc<Change>>,
}

impl ImageGeneratingClient {
    /// Gives this model the images of a generator.
    pub fn new(next: impl ChatClient + 'static, images: impl ImageGenerator + 'static) -> Self {
        Self {
            next: Arc::new(next),
            images: Arc::new(images),
            view: ImageView::default(),
            limit: 10,
            change: None,
        }
    }

    /// Which images the model sees.
    #[must_use]
    pub fn view(mut self, view: ImageView) -> Self {
        self.view = view;
        self
    }

    /// The most image calls of one request. The model has to answer without images after that.
    #[must_use]
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    /// Changes each request for images, for example to give it a header from the values of the run.
    #[must_use]
    pub fn change_request(
        mut self,
        change: impl Fn(&mut ImageRequest, &ModelCallInfo) + Send + Sync + 'static,
    ) -> Self {
        self.change = Some(Arc::new(change));
        self
    }
}

impl ChatClient for ImageGeneratingClient {
    same_as_next!(next);

    fn respond(&self, mut request: ChatRequest) -> ChatStream {
        let options = match take_options(&mut request.options) {
            Ok(options) => options,
            Err(error) => return ChatStream::from_error(error),
        };
        let mut view = View::default();
        view.hide(&mut request.messages, self.view, options.is_some());
        let Some(options) = options else {
            return self.next.respond(request);
        };
        if keeps_calls(self.next.info(), &request.options) {
            // The service wants the results of all calls of an answer at once. This client has some of them, and the run has the others.
            request.options.allow_multiple_tool_calls = Some(false);
        }
        let work = Work {
            next: Arc::clone(&self.next),
            is_over: false,
            workshop: Workshop {
                images: Arc::clone(&self.images),
                change: self.change.clone(),
                options,
                call: request.call.clone(),
                known: view.into_images(),
                left: self.limit,
            },
        };
        let stop = request.call.stop.clone();
        let mut stream = ChatStream::generate(|out| work.run(request, out));
        stream.follow(&stop);
        stream
    }
}

/// The service keeps the conversation, and the model can call an image and a tool of the run in one answer.
fn keeps_calls(client: &ClientInfo, options: &ChatOptions) -> bool {
    let stores =
        options.conversation_id.is_some() || options.store.unwrap_or(client.stores_by_default);
    let is_for_run = |tool: &Tool| {
        !tools::is_ours(tool.name()) && !matches!(tool.runner(), ToolRunner::Service(_))
    };
    stores && options.tools.iter().any(is_for_run)
}

struct Work {
    next: Arc<dyn ChatClient>,
    /// The model had to answer without images.
    is_over: bool,
    workshop: Workshop,
}

impl Work {
    async fn run(
        mut self,
        mut request: ChatRequest,
        out: Emitter<ChatResponseUpdate>,
    ) -> Result<ChatResponse> {
        let mut before = ChatResponse::default();
        // Each answer of the model counts from 0, and the reader sees all of them as one.
        let mut usage = CumulativeUsageProjector::new();
        loop {
            let mut round = Round::default();
            let mut stream = self.next.respond(request.clone());
            while let Some(update) = stream.next().await {
                if let Some(mut update) = round.show(update?) {
                    usage.project(&mut update.contents);
                    out.send(update).await;
                }
            }
            usage.complete_inner_stream();
            let mut response = stream.finish().await?;
            // The service still works on this answer, so its calls are not complete.
            let is_complete = response.continuation_token.is_none();
            let calls = round::image_calls(&response);
            if calls.is_empty() || !is_complete {
                round::hide_calls(&mut response);
                return Ok(joined(before, response));
            }
            // A model that still asks for images after the limit would do it for ever.
            let is_end = self.is_over || round::has_other_calls(&response);
            let made = self.workshop.work(&calls).await?;
            if request.delivery == Delivery::Streamed {
                out.send(round.results(&made, is_end)).await;
            }
            if is_end {
                round::hide_calls(&mut response);
                round::add_results(&mut response, &made);
                return Ok(joined(before, response));
            }
            self.prepare_next(&mut request, &response, &made)?;
            round::hide_calls(&mut response);
            round::add_results(&mut response, &made);
            before = joined(before, response);
        }
    }

    /// The model reads its own calls and what they gave.
    fn prepare_next(
        &mut self,
        request: &mut ChatRequest,
        response: &ChatResponse,
        made: &[tools::Made],
    ) -> Result<()> {
        if let Some(id) = &response.conversation_id {
            // The service has all messages so far.
            request.options.conversation_id = Some(id.clone());
            request.messages.entries_mut().clear();
        } else {
            for message in &response.messages {
                request.messages.push(message.clone());
            }
        }
        let results = made.iter().map(tools::Made::to_result).collect();
        request.messages.push(Message::new(Role::TOOL, results));
        let options = &mut request.options;
        // The model did what it had to do. It must be able to answer now.
        options.tool_choice = options.tool_choice.take().and_then(ToolChoice::after_call);
        if self.workshop.left == 0 {
            self.is_over = true;
            options.tool_choice = Some(without_images(options)?);
        }
        Ok(())
    }
}

/// The model may use what it could use before, only no images.
fn without_images(options: &ChatOptions) -> Result<ToolChoice> {
    let choice = options.tool_choice.as_ref();
    let allowed = choice.and_then(ToolChoice::allowed);
    let names: Vec<_> = match allowed {
        Some(allowed) => allowed.iter().map(String::as_str).collect(),
        None => options
            .tools
            .iter()
            .filter_map(AllowedTools::name_of)
            .collect(),
    };
    let others: Vec<_> = names
        .into_iter()
        .filter(|name| !tools::is_ours(name))
        .collect();
    let is_none = choice.is_some_and(|choice| choice.mode() == ToolMode::None);
    if others.is_empty() || is_none {
        return Ok(ToolChoice::NONE);
    }
    let choice = choice.cloned().unwrap_or(ToolChoice::AUTO);
    choice.only(others)
}

/// One answer from the answers of all rounds.
fn joined(before: ChatResponse, mut last: ChatResponse) -> ChatResponse {
    let mut messages = before.messages;
    messages.append(&mut last.messages);
    last.messages = messages;
    last.usage_details = match (before.usage_details, last.usage_details) {
        (Some(mut before), Some(last)) => {
            before += &last;
            Some(before)
        }
        (before, last) => last.or(before),
    };
    last.unmeasured_usage_counts
        .extend(before.unmeasured_usage_counts);
    last
}
