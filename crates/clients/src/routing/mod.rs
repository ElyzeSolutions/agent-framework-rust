//! Several model clients behind one: a rule chooses the client of a request, and another one can take over after a failure.

mod attempt;
mod failover;
mod ordered;
mod owned;
mod router;
mod semantic;

pub use attempt::Attempt;
pub use failover::FailoverClient;
pub use ordered::OrderedRouter;
pub use owned::shared_info;
pub use router::{Router, RoutingClient, RoutingContext, router_fn};
pub use semantic::{ScoreAggregation, SemanticRouter, SemanticRouterBuilder};
