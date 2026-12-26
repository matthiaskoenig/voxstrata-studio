//! A map whose keys are places ([`crate::command::At`]) as a list of pairs, in the order of the
//! places: JSON's keys are texts (`#[serde(with = "crate::pairs")]`).

use std::collections::{BTreeMap, HashMap};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::command::At;

/// A map by place. The maps are named one by one: a bound on what `&M` iterates over leaves the
/// compiler to search every `IntoIterator` of a reference, which does not end where a crate of
/// the system has one of its own pointer (objc2's `Retained` on macOS).
pub(crate) trait ByPlace: FromIterator<(At, Self::Value)> {
    /// What stands at a place.
    type Value;

    /// The places and what stands at them, in the order of the map.
    fn pairs(&self) -> Vec<(&At, &Self::Value)>;
}

impl<V> ByPlace for HashMap<At, V> {
    type Value = V;

    fn pairs(&self) -> Vec<(&At, &V)> {
        self.iter().collect()
    }
}

impl<V> ByPlace for BTreeMap<At, V> {
    type Value = V;

    fn pairs(&self) -> Vec<(&At, &V)> {
        self.iter().collect()
    }
}

/// Writes `map`.
pub(crate) fn serialize<M, S>(map: &M, serializer: S) -> Result<S::Ok, S::Error>
where
    M: ByPlace,
    M::Value: Serialize,
    S: Serializer,
{
    let mut pairs = map.pairs();
    pairs.sort_unstable_by(|a, b| a.0.cmp(b.0));
    pairs.serialize(serializer)
}

/// Reads one.
pub(crate) fn deserialize<'de, M, D>(deserializer: D) -> Result<M, D::Error>
where
    M: ByPlace,
    M::Value: DeserializeOwned,
    D: Deserializer<'de>,
{
    Ok(Vec::<(At, M::Value)>::deserialize(deserializer)?
        .into_iter()
        .collect())
}
