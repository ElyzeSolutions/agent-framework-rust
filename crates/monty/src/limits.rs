//! What the code can use.

use std::time::Duration;

use agent_framework_core::types::JsonMap;

/// The limits of the interpreter. The time of a tool is not the time of the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceLimits {
    /// The time that the code itself runs.
    pub max_feed_duration: Option<Duration>,
    /// The time that the code runs between two questions to this program.
    pub max_turn_duration: Option<Duration>,
    /// The time that the code can sleep, all together.
    pub max_total_sleep: Option<Duration>,
    /// The bytes of its memory.
    pub max_memory: Option<usize>,
    /// How many calls can be inside of each other. `None` is the value of the interpreter.
    pub max_recursion_depth: Option<usize>,
    /// How many new objects can come before the interpreter cleans up. `None` is the value of the interpreter.
    pub gc_interval: Option<usize>,
    /// How many questions the code can ask this program: calls of tools, files and the rest.
    pub max_suspensions: usize,
}

impl Default for ResourceLimits {
    /// 30 seconds of code, 30 seconds of sleep, 256 MiB, and 1000 questions.
    fn default() -> Self {
        Self {
            max_feed_duration: Some(Duration::from_secs(30)),
            max_turn_duration: None,
            max_total_sleep: Some(Duration::from_secs(30)),
            max_memory: Some(256 * 1024 * 1024),
            max_recursion_depth: None,
            gc_interval: None,
            max_suspensions: 1000,
        }
    }
}

impl ResourceLimits {
    /// The limits with the names of Python. What has no limit is left out.
    pub(crate) fn to_json(&self) -> JsonMap {
        let mut json = JsonMap::new();
        for (name, time) in [
            ("max_feed_duration_secs", self.max_feed_duration),
            ("max_turn_duration_secs", self.max_turn_duration),
            ("max_total_sleep_secs", self.max_total_sleep),
        ] {
            if let Some(time) = time {
                json.insert(name.to_owned(), time.as_secs_f64().into());
            }
        }
        for (name, count) in [
            ("max_memory", self.max_memory),
            ("max_recursion_depth", self.max_recursion_depth),
            ("gc_interval", self.gc_interval),
            ("max_suspensions", Some(self.max_suspensions)),
        ] {
            if let Some(count) = count {
                json.insert(name.to_owned(), count.into());
            }
        }
        json
    }

    /// The most time that a good interpreter can need for its part. `None` when the code can run for ever.
    pub(crate) fn whole_time(&self) -> Option<Duration> {
        Some(
            self.max_feed_duration?
                .saturating_add(self.max_total_sleep?),
        )
    }
}
