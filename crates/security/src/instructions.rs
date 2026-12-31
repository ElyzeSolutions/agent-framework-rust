//! What the model must know about hidden contents.

/// Tells a model how to work with hidden contents. [`SecureAgent`](crate::SecureAgent) adds it to each run.
pub const SECURITY_INSTRUCTIONS: &str = include_str!("instructions.md");
