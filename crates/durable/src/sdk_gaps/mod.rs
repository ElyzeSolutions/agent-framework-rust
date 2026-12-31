//! Ways around what our SDK of the scheduler does not have yet. Each module goes when the SDK has the function.

/// The SDK takes handlers that are no futures.
pub(crate) mod async_handlers;
/// The SDK has the code of a worker only together with a stream.
pub(crate) mod execute;
/// The host in memory of the SDK does one step at a time.
pub(crate) mod memory_worker;
/// The SDK takes names that live as long as the program.
pub(crate) mod names;
/// The ready worker of the SDK does one step at a time.
pub(crate) mod parallel_worker;
