//! Sends only the tools that fit the request.

use std::collections::{BTreeSet, HashMap};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::embedding::EmbeddingClient;
use agent_framework_core::types::Result;
use agent_framework_core::{
    BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Tool, ToolRunner,
};

use crate::similar::{cosine, last_question, vectors};

/// Chooses the tools of a request.
pub trait ToolSelector: Send + Sync {
    /// The tools that the model sees. The request has all of them.
    fn select<'a>(&'a self, request: &'a ChatRequest) -> BoxFuture<'a, Result<Vec<Tool>>>;
}

/// Asks a [`ToolSelector`] before each request, so a model with hundreds of tools sees only a few.
///
/// The run still knows all tools. A model that searches for tools itself does not need this, see
/// [`Tool::deferred`](agent_framework_core::Tool::deferred).
pub struct ToolSelectingClient {
    next: Arc<dyn ChatClient>,
    selector: Arc<dyn ToolSelector>,
}

impl ToolSelectingClient {
    /// Chooses the tools for the requests of this client.
    pub fn new(next: impl ChatClient + 'static, selector: impl ToolSelector + 'static) -> Self {
        Self {
            next: Arc::new(next),
            selector: Arc::new(selector),
        }
    }
}

impl ChatClient for ToolSelectingClient {
    fn info(&self) -> &ClientInfo {
        self.next.info()
    }

    fn respond(&self, mut request: ChatRequest) -> ChatStream {
        if request.options.tools.is_empty() {
            return self.next.respond(request);
        }
        let next = Arc::clone(&self.next);
        let selector = Arc::clone(&self.selector);
        let caller = request.call.stop.clone();
        let mut stream = ChatStream::from_future(async move {
            let tools = selector.select(&request).await?;
            request.options.tools = tools;
            Ok(next.respond(request))
        });
        stream.follow(&caller);
        stream
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.next.close()
    }
}

type Rule = dyn Fn(&Tool) -> bool + Send + Sync;

/// Keeps the tools whose name and description are nearest to the last message of the person.
///
/// The whole conversation would be too long for the client that makes the vectors. The last message also stays the same in a run, so
/// all requests of the run have the same tools.
///
/// These tools always stay: the ones that the tool choice names, the ones of the service, for example a web search, and the ones of
/// [`always`](Self::always). They count for the limit too. The order of the tools does not change, so the cache of the service can
/// still use the start of the request. The vector of a tool is made one time.
pub struct NearestTools {
    embedder: Arc<dyn EmbeddingClient>,
    limit: NonZeroUsize,
    always: Option<Arc<Rule>>,
    known: Mutex<HashMap<String, Arc<[f32]>>>,
}

impl NearestTools {
    /// Keeps this number of tools.
    pub fn new(embedder: impl EmbeddingClient + 'static, limit: NonZeroUsize) -> Self {
        Self {
            embedder: Arc::new(embedder),
            limit,
            always: None,
            known: Mutex::default(),
        }
    }

    /// Always sends the tools for which this rule is true.
    #[must_use]
    pub fn always(mut self, rule: impl Fn(&Tool) -> bool + Send + Sync + 'static) -> Self {
        self.always = Some(Arc::new(rule));
        self
    }

    fn known(&self) -> MutexGuard<'_, HashMap<String, Arc<[f32]>>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn must_stay(&self, tool: &Tool, request: &ChatRequest) -> bool {
        let choice = request.options.tool_choice.as_ref();
        let is_named = choice.is_some_and(|choice| {
            choice.function.as_deref() == Some(tool.name())
                || choice
                    .allowed
                    .iter()
                    .flatten()
                    .any(|name| name == tool.name())
        });
        is_named
            || matches!(tool.runner(), ToolRunner::Service(_))
            || self.always.as_ref().is_some_and(|rule| rule(tool))
    }

    /// The vector of each text, in the same order.
    async fn vectors_of(&self, texts: &[String]) -> Result<Vec<Arc<[f32]>>> {
        // Another request can clear the known vectors at any time, so this one takes its own references now.
        let mut found: HashMap<&str, Arc<[f32]>> = {
            let known = self.known();
            let texts = texts.iter().map(String::as_str);
            texts
                .filter_map(|text| Some((text, Arc::clone(known.get(text)?))))
                .collect()
        };
        let texts_once: BTreeSet<&str> = texts.iter().map(String::as_str).collect();
        let missing = texts_once
            .into_iter()
            .filter(|text| !found.contains_key(text));
        let missing: Vec<&str> = missing.collect();
        if !missing.is_empty() {
            let new = vectors(self.embedder.as_ref(), missing.iter().copied()).await?;
            found.extend(missing.into_iter().zip(new.into_iter().map(Arc::from)));
            let mut known = self.known();
            // Tools can come and go for ever, for example the ones of a server for each person.
            if known.len() > 4 * texts.len() + 1024 {
                known.clear();
            }
            let all = found.iter();
            known.extend(all.map(|(text, vector)| ((*text).to_owned(), Arc::clone(vector))));
        }
        let all = texts.iter().filter_map(|text| found.get(text.as_str()));
        Ok(all.cloned().collect())
    }

    async fn nearest(&self, request: &ChatRequest) -> Result<Vec<Tool>> {
        let tools = &request.options.tools;
        if tools.len() <= self.limit.get() {
            return Ok(tools.clone());
        }
        let Some(question) = last_question(request) else {
            return Ok(tools.clone());
        };
        let mut stays: Vec<bool> = tools
            .iter()
            .map(|tool| self.must_stay(tool, request))
            .collect();
        let places = self.limit.get().saturating_sub(count(&stays));
        if places > 0 {
            let others: Vec<(usize, &Tool)> = tools
                .iter()
                .enumerate()
                .zip(&stays)
                .filter_map(|(tool, stays)| (!stays).then_some(tool))
                .collect();
            let texts: Vec<String> = others.iter().map(|(_, tool)| text_of(tool)).collect();
            let known = self.vectors_of(&texts).await?;
            let question = vectors(self.embedder.as_ref(), [question.as_str()]).await?;
            let question = question.first().map_or(&[][..], Vec::as_slice);
            let mut scores = Vec::with_capacity(others.len());
            for ((place, _), vector) in others.iter().zip(&known) {
                scores.push((*place, cosine(question, vector)?));
            }
            scores.sort_by(|(_, one), (_, two)| two.total_cmp(one));
            for (place, _) in scores.into_iter().take(places) {
                if let Some(stays) = stays.get_mut(place) {
                    *stays = true;
                }
            }
        }
        let kept = tools.iter().zip(stays).filter(|(_, stays)| *stays);
        Ok(kept.map(|(tool, _)| tool.clone()).collect())
    }
}

fn count(stays: &[bool]) -> usize {
    stays.iter().filter(|stays| **stays).count()
}

fn text_of(tool: &Tool) -> String {
    let spec = tool.spec();
    if spec.description.trim().is_empty() {
        spec.name.clone()
    } else {
        format!("{}\n{}", spec.name, spec.description)
    }
}

impl ToolSelector for NearestTools {
    fn select<'a>(&'a self, request: &'a ChatRequest) -> BoxFuture<'a, Result<Vec<Tool>>> {
        Box::pin(self.nearest(request))
    }
}
