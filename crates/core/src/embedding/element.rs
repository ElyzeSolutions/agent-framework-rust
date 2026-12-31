use std::fmt;

/// The kind of number in a vector.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Element {
    /// 16 bit float. The framework keeps it as a 32 bit float.
    Float16,
    /// 32 bit float, the normal case.
    Float32,
    /// 64 bit float.
    Float64,
    /// 8 bit integer.
    Int8,
    /// 16 bit integer.
    Int16,
    /// 32 bit integer.
    Int32,
    /// 64 bit integer.
    Int64,
    /// 8 bit integer without a sign.
    Uint8,
    /// 16 bit integer without a sign.
    Uint16,
    /// 32 bit integer without a sign.
    Uint32,
    /// 64 bit integer without a sign.
    Uint64,
    /// One bit.
    Bit,
    /// A name that one store understands.
    Other(String),
}

impl Element {
    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Float16 => "float16",
            Self::Float32 => "float32",
            Self::Float64 => "float64",
            Self::Int8 => "int8",
            Self::Int16 => "int16",
            Self::Int32 => "int32",
            Self::Int64 => "int64",
            Self::Uint8 => "uint8",
            Self::Uint16 => "uint16",
            Self::Uint32 => "uint32",
            Self::Uint64 => "uint64",
            Self::Bit => "bit",
            Self::Other(name) => name,
        }
    }
}

impl fmt::Display for Element {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&str> for Element {
    fn from(name: &str) -> Self {
        match name {
            "float16" => Self::Float16,
            "float32" => Self::Float32,
            "float64" => Self::Float64,
            "int8" => Self::Int8,
            "int16" => Self::Int16,
            "int32" => Self::Int32,
            "int64" => Self::Int64,
            "uint8" => Self::Uint8,
            "uint16" => Self::Uint16,
            "uint32" => Self::Uint32,
            "uint64" => Self::Uint64,
            "bit" => Self::Bit,
            _ => Self::Other(name.to_owned()),
        }
    }
}
