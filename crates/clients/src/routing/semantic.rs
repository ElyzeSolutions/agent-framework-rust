//! The client whose examples are nearest to the question.

use std::sync::Arc;

use agent_framework_core::embedding::EmbeddingClient;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ChatClient};
use tokio::sync::OnceCell;

use super::owned::{close_all, different};
use super::{Router, RoutingContext};
use crate::similar::{cosine, last_question, vectors};

/// How the scores of several examples of one client become one score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ScoreAggregation {
    /// Their mean.
    #[default]
    Mean,
    /// Their sum, so many good examples count more than one.
    Sum,
}

/// Compares the last message of the person with examples of each client, and takes the nearest client.
///
/// The examples get their vectors at the first request, one time. A question without a text, and one that is near to nothing, goes to
/// the default client.
pub struct SemanticRouter {
    embedder: Arc<dyn EmbeddingClient>,
    default: Arc<dyn ChatClient>,
    /// Each example with the place of its client in `clients`.
    examples: Vec<(usize, String)>,
    clients: Vec<Arc<dyn ChatClient>>,
    threshold: f64,
    top: usize,
    aggregation: ScoreAggregation,
    stays_open: bool,
    vectors: OnceCell<Vec<Vec<f32>>>,
}

/// Makes a [`SemanticRouter`].
#[must_use]
pub struct SemanticRouterBuilder {
    router: SemanticRouter,
    is_blank: bool,
}

impl SemanticRouter {
    /// Starts with the client that makes the vectors and with the default client.
    pub fn builder(
        embedder: impl EmbeddingClient + 'static,
        default: Arc<dyn ChatClient>,
    ) -> SemanticRouterBuilder {
        SemanticRouterBuilder {
            router: Self {
                embedder: Arc::new(embedder),
                default,
                examples: Vec::new(),
                clients: Vec::new(),
                threshold: 0.3,
                top: 1,
                aggregation: ScoreAggregation::Mean,
                stays_open: false,
                vectors: OnceCell::new(),
            },
            is_blank: false,
        }
    }

    /// All clients, also the default one, each one once.
    pub fn clients(&self) -> impl Iterator<Item = &Arc<dyn ChatClient>> {
        different(std::iter::once(&self.default).chain(&self.clients)).into_iter()
    }

    async fn nearest(&self, question: &str) -> Result<&Arc<dyn ChatClient>> {
        let texts = self.examples.iter().map(|(_, text)| text.as_str());
        let examples = self
            .vectors
            .get_or_try_init(|| vectors(self.embedder.as_ref(), texts))
            .await?;
        let question = vectors(self.embedder.as_ref(), [question]).await?;
        let question = question.first().map_or(&[][..], Vec::as_slice);

        let mut scores = Vec::with_capacity(examples.len());
        for ((client, _), example) in self.examples.iter().zip(examples) {
            scores.push((*client, cosine(question, example)?));
        }
        // A stable sort: of two equal scores the earlier example counts.
        scores.sort_by(|(_, one), (_, two)| two.total_cmp(one));
        scores.truncate(self.top);

        // The clients in the order of their best example.
        let mut sums: Vec<(usize, f64, f64)> = Vec::new();
        for (client, score) in scores {
            match sums.iter_mut().find(|(known, ..)| *known == client) {
                Some((_, sum, count)) => {
                    *sum += score;
                    *count += 1.0;
                }
                None => sums.push((client, score, 1.0)),
            }
        }
        let mut best: Option<(usize, f64)> = None;
        for (client, sum, count) in sums {
            let score = match self.aggregation {
                ScoreAggregation::Mean => sum / count,
                ScoreAggregation::Sum => sum,
            };
            if best.is_none_or(|(_, known)| score > known) {
                best = Some((client, score));
            }
        }
        let best = best.filter(|(_, score)| *score >= self.threshold);
        Ok(best
            .and_then(|(client, _)| self.clients.get(client))
            .unwrap_or(&self.default))
    }
}

impl SemanticRouterBuilder {
    /// Adds a client with examples of what a person asks it.
    pub fn client<T: Into<String>>(
        mut self,
        client: Arc<dyn ChatClient>,
        examples: impl IntoIterator<Item = T>,
    ) -> Self {
        let clients = &mut self.router.clients;
        let known = clients.iter().position(|known| Arc::ptr_eq(known, &client));
        let place = known.unwrap_or_else(|| {
            clients.push(client);
            clients.len() - 1
        });
        let before = self.router.examples.len();
        let examples = examples.into_iter().map(|text| (place, text.into()));
        self.router.examples.extend(examples);
        let new = self.router.examples.get(before..).unwrap_or_default();
        self.is_blank |= new.is_empty() || new.iter().any(|(_, text)| text.trim().is_empty());
        self
    }

    /// The lowest score that counts, 0.3 without this. A score is between -1 and 1, and a sum of `n` scores between -n and n.
    pub const fn threshold(mut self, threshold: f64) -> Self {
        self.router.threshold = threshold;
        self
    }

    /// How many of the nearest examples count, 1 without this.
    pub const fn top(mut self, count: usize) -> Self {
        self.router.top = count;
        self
    }

    /// How several examples of one client count together.
    pub const fn aggregation(mut self, aggregation: ScoreAggregation) -> Self {
        self.router.aggregation = aggregation;
        self
    }

    /// The clients belong to somebody else: closing the router does not close them.
    pub const fn leave_open(mut self) -> Self {
        self.router.stays_open = true;
        self
    }

    /// Checks the settings and gives the router.
    ///
    /// # Errors
    ///
    /// There is no client with examples, an example is blank, or a number is outside of its limits.
    pub fn build(self) -> Result<SemanticRouter> {
        let router = self.router;
        let limit = match router.aggregation {
            ScoreAggregation::Mean => 1.0,
            ScoreAggregation::Sum => f64::from(u32::try_from(router.top).unwrap_or(u32::MAX)),
        };
        let problem = if router.clients.is_empty() {
            "At least one client with examples must be provided."
        } else if self.is_blank {
            "Every client must have at least one example, and no example can be blank."
        } else if router.top == 0 {
            "The number of examples that count must be greater than zero."
        } else if !(-limit..=limit).contains(&router.threshold) {
            "The threshold is outside of the possible scores."
        } else {
            return Ok(router);
        };
        Err(Error::new(ErrorKind::InvalidValue, problem))
    }
}

impl Router for SemanticRouter {
    fn select<'a>(
        &'a self,
        context: &'a mut RoutingContext,
    ) -> BoxFuture<'a, Result<Arc<dyn ChatClient>>> {
        let question = last_question(&context.request);
        Box::pin(async move {
            Ok(Arc::clone(match question {
                Some(question) => self.nearest(&question).await?,
                None => &self.default,
            }))
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            if self.stays_open {
                return Ok(());
            }
            close_all(self.clients()).await
        })
    }
}
