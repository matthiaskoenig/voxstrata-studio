//! Numbers as JSON holds them, and those it has none for: an infinity and a NaN cross as their
//! names (`#[serde(with = "voxstrata_data::exact")]`). JSON writes them as null, which reads as
//! none.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A number, or the name of one that JSON does not have.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Number {
    Finite(f64),
    Named(Name),
}

#[derive(Serialize, Deserialize)]
enum Name {
    #[serde(rename = "inf")]
    Infinity,
    #[serde(rename = "-inf")]
    MinusInfinity,
    #[serde(rename = "nan")]
    NaN,
}

impl From<f64> for Number {
    fn from(v: f64) -> Number {
        match v {
            _ if v.is_nan() => Number::Named(Name::NaN),
            f64::INFINITY => Number::Named(Name::Infinity),
            f64::NEG_INFINITY => Number::Named(Name::MinusInfinity),
            _ => Number::Finite(v),
        }
    }
}

impl From<Number> for f64 {
    fn from(n: Number) -> f64 {
        match n {
            Number::Finite(v) => v,
            Number::Named(Name::Infinity) => f64::INFINITY,
            Number::Named(Name::MinusInfinity) => f64::NEG_INFINITY,
            Number::Named(Name::NaN) => f64::NAN,
        }
    }
}

/// What holds numbers that may be infinite.
pub trait Exact: Sized {
    /// Writes them.
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error>;
    /// Reads them.
    fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error>;
}

impl Exact for Option<f64> {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.map(Number::from).serialize(serializer)
    }

    fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Option::<Number>::deserialize(deserializer)?.map(f64::from))
    }
}

impl Exact for [f64; 2] {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.map(Number::from).serialize(serializer)
    }

    fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(<[Number; 2]>::deserialize(deserializer)?.map(f64::from))
    }
}

/// Writes `value`.
pub fn serialize<T: Exact, S: Serializer>(value: &T, serializer: S) -> Result<S::Ok, S::Error> {
    value.write(serializer)
}

/// Reads one.
pub fn deserialize<'de, T: Exact, D: Deserializer<'de>>(deserializer: D) -> Result<T, D::Error> {
    T::read(deserializer)
}
