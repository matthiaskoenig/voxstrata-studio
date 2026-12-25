//! The time courses of a result/5 store (`totals/*`): amounts, flows through each boundary tag,
//! uptake into the cells, the balance and the regions.

use voxstrata_data::DataError;

use crate::IoError;
use crate::zarr3::{Array, Store, metadata, metadata_if_any};

/// The groups the totals are chosen from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TotalGroup {
    /// The amount of a field in the blood, the bile or the lumen.
    Amounts,
    /// What entered and left through each boundary tag.
    Flows,
    /// What went into the cells.
    Uptake,
    /// The balance of a field: its residual and the continuity compensation.
    Balance,
    /// The amounts and means over the regions.
    Regions,
}

/// The group of the total `name` (the names of `docs/contracts.md`, result/5 `totals`).
pub fn total_group(name: &str) -> TotalGroup {
    if name.starts_with("region.") {
        TotalGroup::Regions
    } else if name.ends_with(".residual") || name.ends_with(".continuity") {
        TotalGroup::Balance
    } else if name.contains(".inflow.") || name.contains(".outflow.") {
        TotalGroup::Flows
    } else if name.starts_with("cells.") || name.ends_with(".cells") {
        TotalGroup::Uptake
    } else {
        TotalGroup::Amounts
    }
}

/// One time course.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TotalSeries {
    /// Its name (`ged.amount.blood`).
    pub name: String,
    /// What it is in plain English (`ged in the blood`); `None` in a store written before the
    /// engine named them, and in a result/4 store, which does not name them.
    pub long_name: Option<String>,
    /// Its units.
    pub units: String,
    /// What it counts, in a sentence or two (empty: not said).
    pub description: String,
    /// Its group.
    pub group: TotalGroup,
    /// Its values at the times of [`Totals::time`].
    pub values: Vec<f64>,
}

/// The time courses of a run.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Totals {
    /// The times in s.
    pub time: Vec<f64>,
    /// The courses, in the store's order.
    pub series: Vec<TotalSeries>,
}

/// Every value of the one-dimensional array at `path`, with its metadata.
pub(crate) async fn course(
    store: &dyn Store,
    path: &str,
) -> Result<(Vec<f64>, serde_json::Value), DataError> {
    let meta = metadata(store, path).await?;
    let array = Array::from_metadata(path, &meta)?;
    let n = array.shape().first().copied().unwrap_or(0);
    let values = if n == 0 {
        Vec::new()
    } else {
        array.read_region_f64(store, &[0], &[n]).await?
    };
    Ok((values, meta))
}

/// The totals of `store`; `None` for a store without them.
pub(crate) async fn read(store: &dyn Store) -> Result<Option<Totals>, IoError> {
    let Some(group) = metadata_if_any(store, "totals").await? else {
        return Ok(None);
    };
    let names: Vec<String> = group["attributes"]["names"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let (time, _) = course(store, "totals/time").await?;
    let paths: Vec<String> = names.iter().map(|n| format!("totals/{n}")).collect();
    let read = futures_util::future::join_all(paths.iter().map(|path| course(store, path))).await;
    let mut series = Vec::with_capacity(names.len());
    for (name, read) in names.into_iter().zip(read) {
        let (values, meta) = read?;
        let attributes = &meta["attributes"];
        series.push(TotalSeries {
            group: total_group(&name),
            long_name: attributes["long_name"].as_str().map(str::to_owned),
            units: attributes["units"].as_str().unwrap_or_default().to_owned(),
            description: attributes["description"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            values,
            name,
        });
    }
    Ok(Some(Totals { time, series }))
}
