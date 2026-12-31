//! Names with a known list and room for the names of one store.

use std::fmt;

/// Makes an enum of names that also takes a name that is not in the list.
macro_rules! open_names {
    ($(#[$doc:meta])* $name:ident { $($(#[$item_doc:meta])* $item:ident => $text:literal,)* }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $($(#[$item_doc])* $item,)*
            /// A name that one store understands.
            Other(String),
        }

        impl $name {
            /// The name.
            #[must_use]
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$item => $text,)*
                    Self::Other(name) => name,
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl From<&str> for $name {
            fn from(name: &str) -> Self {
                match name {
                    $($text => Self::$item,)*
                    _ => Self::Other(name.to_owned()),
                }
            }
        }
    };
}

open_names! {
    /// The kind of number in a vector field.
    Element {
        /// 16 bit float. The framework keeps it as a 32 bit float.
        Float16 => "float16",
        /// 32 bit float, the normal case.
        Float32 => "float32",
        /// 64 bit float.
        Float64 => "float64",
        /// 8 bit integer.
        Int8 => "int8",
        /// 16 bit integer.
        Int16 => "int16",
        /// 32 bit integer.
        Int32 => "int32",
        /// 64 bit integer.
        Int64 => "int64",
        /// 8 bit integer without a sign.
        Uint8 => "uint8",
        /// 16 bit integer without a sign.
        Uint16 => "uint16",
        /// 32 bit integer without a sign.
        Uint32 => "uint32",
        /// 64 bit integer without a sign.
        Uint64 => "uint64",
        /// One bit.
        Bit => "bit",
    }
}

open_names! {
    /// How a store finds near vectors.
    IndexKind {
        /// The store decides.
        Default => "default",
        /// A graph. Fast, with a small loss of matches.
        Hnsw => "hnsw",
        /// No index: the store compares every vector.
        Flat => "flat",
        /// Groups of near vectors.
        IvfFlat => "ivf_flat",
        /// A graph on disk.
        DiskAnn => "disk_ann",
        /// Every vector, in a smaller form.
        QuantizedFlat => "quantized_flat",
        /// Flat at first, a graph when there are many vectors.
        Dynamic => "dynamic",
    }
}

open_names! {
    /// How near two vectors are.
    Metric {
        /// The store decides.
        Default => "DEFAULT",
        /// 1 is the same direction. A bigger score is better.
        CosineSimilarity => "cosine_similarity",
        /// 0 is the same direction. A smaller score is better.
        CosineDistance => "cosine_distance",
        /// The dot product. A bigger score is better.
        DotProduct => "dot_prod",
        /// The dot product with the other sign. A smaller score is better.
        NegativeDotProduct => "negative_dot_prod",
        /// The straight way between two points.
        EuclideanDistance => "euclidean_distance",
        /// The same without the root.
        EuclideanSquaredDistance => "euclidean_squared_distance",
        /// The way along the axes.
        Manhattan => "manhattan",
        /// The part of the dimensions that differ.
        Hamming => "hamming",
    }
}

impl Metric {
    /// True when a bigger score is a better match.
    #[must_use]
    pub const fn bigger_is_better(&self) -> bool {
        matches!(self, Self::CosineSimilarity | Self::DotProduct)
    }

    /// True when the score is as good as the threshold or better. A store with an own metric has its own rule.
    #[must_use]
    pub fn reaches(&self, score: f64, threshold: f64) -> bool {
        if self.bigger_is_better() {
            score >= threshold
        } else {
            score <= threshold
        }
    }
}
