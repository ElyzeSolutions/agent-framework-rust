//! What the framework measures.

pub mod retention;

/// How the values of a measurement come together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MetricKind {
    /// How many values are in each bucket.
    Histogram,
    /// A sum that only grows.
    Counter,
}

/// A kind of measurement.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Metric {
    /// The name.
    pub name: &'static str,
    /// The unit.
    pub unit: &'static str,
    /// What it says.
    pub description: &'static str,
    /// How its values come together.
    pub kind: MetricKind,
    /// The upper limits of the buckets of a histogram. Without them the store takes its usual ones.
    pub limits: &'static [f64],
    /// The meter, when it is not the one of the framework.
    pub meter: Option<&'static str>,
}

/// One measured value.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Amount {
    /// A time.
    Seconds(f64),
    /// A number of tokens.
    Tokens(u64),
    /// A number of other things, for example of bytes.
    Count(u64),
}

/// The value of an attribute of a measurement.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttributeValue {
    /// A text.
    Text(String),
    /// A whole number.
    Number(i64),
    /// Yes or no.
    Flag(bool),
}

impl From<bool> for AttributeValue {
    fn from(flag: bool) -> Self {
        Self::Flag(flag)
    }
}

impl From<&str> for AttributeValue {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for AttributeValue {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<u16> for AttributeValue {
    fn from(number: u16) -> Self {
        Self::Number(number.into())
    }
}

/// The attributes of a measurement. They never hold an id, an option or a text of a conversation.
pub type MetricAttributes = Vec<(&'static str, AttributeValue)>;

const SECONDS: &[f64] = &[
    0.01, 0.02, 0.04, 0.08, 0.16, 0.32, 0.64, 1.28, 2.56, 5.12, 10.24, 20.48, 40.96, 81.92,
];

/// The time of one request to a model.
pub const OPERATION_DURATION: Metric = Metric {
    name: "gen_ai.client.operation.duration",
    unit: "s",
    description: "Captures the duration of operations of function-invoking chat clients",
    kind: MetricKind::Histogram,
    limits: SECONDS,
    meter: None,
};

/// The tokens of one request, one value for the request and one for the answer.
pub const TOKEN_USAGE: Metric = Metric {
    name: "gen_ai.client.token.usage",
    unit: "tokens",
    description: "Captures the token usage of chat clients",
    kind: MetricKind::Histogram,
    limits: &[
        1.0,
        4.0,
        16.0,
        64.0,
        256.0,
        1024.0,
        4096.0,
        16384.0,
        65536.0,
        262_144.0,
        1_048_576.0,
        4_194_304.0,
        16_777_216.0,
        67_108_864.0,
    ],
    meter: None,
};

/// The time of one run of a tool.
pub const TOOL_DURATION: Metric = Metric {
    name: "agent_framework.function.invocation.duration",
    unit: "s",
    description: "Measures the duration of a function's execution",
    kind: MetricKind::Histogram,
    limits: SECONDS,
    meter: None,
};

/// The time until the first part of a stream came. Python has no such measurement.
pub const TIME_TO_FIRST_CHUNK: Metric = Metric {
    name: "gen_ai.client.operation.time_to_first_chunk",
    unit: "s",
    description: "Measures the time to receive the first chunk in a streaming operation",
    kind: MetricKind::Histogram,
    limits: SECONDS,
    meter: None,
};

/// The time between two parts of a stream. Python has no such measurement.
pub const TIME_PER_OUTPUT_CHUNK: Metric = Metric {
    name: "gen_ai.client.operation.time_per_output_chunk",
    unit: "s",
    description: "Measures the time per output chunk in a streaming operation",
    kind: MetricKind::Histogram,
    limits: SECONDS,
    meter: None,
};

/// The time of one request about files at a provider. Python has no such measurement.
pub const FILES_DURATION: Metric = Metric {
    name: "files.client.operation.duration",
    unit: "s",
    description: "Measures the duration of a file operation",
    kind: MetricKind::Histogram,
    limits: SECONDS,
    meter: None,
};

/// All kinds of measurements of the framework that belong to its own meter. The other ones are in [`retention::ALL`].
pub const METRICS: &[Metric] = &[
    OPERATION_DURATION,
    TOKEN_USAGE,
    TOOL_DURATION,
    TIME_TO_FIRST_CHUNK,
    TIME_PER_OUTPUT_CHUNK,
    FILES_DURATION,
];
