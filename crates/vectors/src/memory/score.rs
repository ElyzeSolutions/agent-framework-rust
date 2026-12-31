//! How near two vectors are.

use agent_framework_types::{Error, ErrorKind, Result};

use super::STORE;
use crate::definition::Metric;
use crate::vector::Vector;

/// Compares one query with many vectors.
pub(super) struct Scorer<'a> {
    query: &'a Vector,
    numbers: Vec<f64>,
    metric: Metric,
}

fn wrong(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}

fn numbers(vector: &Vector) -> Result<Vec<f64>> {
    let numbers = vector.to_f64().ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidType,
            "A vector must contain a numeric sequence.",
        )
    })?;
    if numbers.iter().all(|number| number.is_finite()) {
        return Ok(numbers);
    }
    Err(wrong("A vector must contain only finite numbers."))
}

impl<'a> Scorer<'a> {
    pub(super) fn new(query: &'a Vector, metric: &Metric) -> Result<Self> {
        let metric = match metric {
            Metric::Default => Metric::CosineDistance,
            Metric::Other(name) => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("Distance function '{name}' is not supported by {STORE}."),
                ));
            }
            metric => metric.clone(),
        };
        Ok(Self {
            numbers: numbers(query)?,
            query,
            metric,
        })
    }

    pub(super) fn metric(&self) -> &Metric {
        &self.metric
    }

    pub(super) fn score(&self, stored: &Vector) -> Result<f64> {
        let query = &self.numbers;
        let other = numbers(stored)?;
        if query.len() != other.len() {
            return Err(wrong(format!(
                "Query and stored vectors must have the same length; got {} and {}.",
                query.len(),
                other.len()
            )));
        }
        let pairs = || query.iter().copied().zip(other.iter().copied());
        let dot = || pairs().map(|(left, right)| left * right).sum::<f64>();
        let score = match self.metric {
            Metric::CosineSimilarity => cosine(query, &other)?,
            Metric::CosineDistance => 1.0 - cosine(query, &other)?,
            Metric::DotProduct => dot(),
            Metric::NegativeDotProduct => -dot(),
            // `hypot` keeps the size: the square of a big difference would not fit.
            Metric::EuclideanDistance => {
                pairs().fold(0.0_f64, |sum, (left, right)| sum.hypot(left - right))
            }
            Metric::EuclideanSquaredDistance => {
                pairs().map(|(left, right)| (left - right).powi(2)).sum()
            }
            Metric::Manhattan => pairs().map(|(left, right)| (left - right).abs()).sum(),
            Metric::Hamming => different_part(self.query, stored, query, &other),
            Metric::Default | Metric::Other(_) => f64::NAN,
        };
        if score.is_finite() {
            return Ok(score);
        }
        Err(wrong(format!(
            "Distance function '{}' produced a non-finite score.",
            self.metric
        )))
    }
}

/// Scales each vector by its biggest number first. So very big and very small numbers keep their direction.
fn cosine(left: &[f64], right: &[f64]) -> Result<f64> {
    let scaled = |values: &[f64]| {
        let scale = values
            .iter()
            .fold(0.0_f64, |most, value| most.max(value.abs()));
        (scale > 0.0).then(|| values.iter().map(|value| value / scale).collect::<Vec<_>>())
    };
    let (Some(left), Some(right)) = (scaled(left), scaled(right)) else {
        return Err(wrong(
            "Cosine distance is undefined for zero-magnitude vectors.",
        ));
    };
    let norm = |values: &[f64]| values.iter().map(|value| value * value).sum::<f64>().sqrt();
    let dot: f64 = left
        .iter()
        .zip(&right)
        .map(|(left, right)| left * right)
        .sum();
    Ok((dot / (norm(&left) * norm(&right))).clamp(-1.0, 1.0))
}

/// The part of the dimensions that differ. Big integers are compared as integers: as a float, two of them can become equal.
#[expect(
    clippy::cast_precision_loss,
    reason = "a vector has far fewer dimensions than a float has digits"
)]
fn different_part(left: &Vector, right: &Vector, left_floats: &[f64], right_floats: &[f64]) -> f64 {
    let different = match (left, right) {
        (Vector::I64(left), Vector::I64(right)) => count(left, right),
        (Vector::U64(left), Vector::U64(right)) => count(left, right),
        _ => count(left_floats, right_floats),
    };
    different as f64 / left_floats.len() as f64
}

fn count<T: PartialEq>(left: &[T], right: &[T]) -> usize {
    left.iter()
        .zip(right)
        .filter(|(left, right)| left != right)
        .count()
}
