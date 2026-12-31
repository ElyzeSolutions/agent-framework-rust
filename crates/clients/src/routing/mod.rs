//! Several model clients behind one: a rule chooses the client of a request, and another one can take over after a failure.
//!
//! Each client that is asked gets the whole request: the messages, the options and the values of the run. So a header that one run adds,
//! for example with a credential, goes to each of these clients. Put only services behind one client that may see the same data.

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
