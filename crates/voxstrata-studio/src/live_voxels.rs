//! The voxel store of the page's run ([`SourceSpec::Live`]): the page holds it in its memory
//! as the run writes it, and each reader of its bricks opens it where it runs. The page (and a
//! native window's host, on any of its threads) reads the store itself ([`set`]); the web
//! build's mesh worker, which holds none of the page's memory, asks the page for each key it
//! reads ([`crate::mesh_worker::PageStore`]) and makes the bricks the render worker asks of it.
//!
//! A reader's copy of the store learns of the times written since it opened from the root
//! again: a brick of a time past what it knew is read once more after a refresh, so that a time
//! the page counts as written is never refused as unwritten elsewhere.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use voxstrata_data::volume::BrickSource;
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_io::result5::ResultStore;
use voxstrata_io::zarr3::{MemoryStore, Store};
use voxstrata_render::volume::{Brick, BrickKey, VolumeGrid};

/// The stores of the page's runs, by run: each held until its owner releases it
/// ([`release`]), so that runs open at once (two elements', two panels') never evict each
/// other.
static PAGE: Mutex<BTreeMap<u32, MemoryStore>> = Mutex::new(BTreeMap::new());

/// The runs whose stores their owners want, from the open of each asked ([`hold`]) until
/// it is let go ([`release`]): an open which ends after its run was let go keeps nothing.
static HELD: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// Hold `store` as the voxel store of the page's run `run`, beside the other runs' held.
pub fn set(run: u32, store: MemoryStore) {
    hold(run);
    PAGE.lock().expect("the page's runs").insert(run, store);
}

/// Want run `run`'s store, by its owner, as it asks the store opened: [`keep`] keeps it then.
pub fn hold(run: u32) {
    HELD.lock().expect("the runs held").insert(run);
}

/// Whether run `run`'s store is wanted ([`hold`]), not let go since.
pub fn held(run: u32) -> bool {
    HELD.lock().expect("the runs held").contains(&run)
}

/// Hold `store` as run `run`'s, as its open asked ([`hold`]): `false`, keeping nothing, where
/// the run was let go while it opened.
pub fn keep(run: u32, store: MemoryStore) -> bool {
    let held = HELD.lock().expect("the runs held");
    if held.contains(&run) {
        PAGE.lock().expect("the page's runs").insert(run, store);
        true
    } else {
        false
    }
}

/// The voxel store of the page's run `run`, where this instance holds it.
pub fn store_of(run: u32) -> Option<MemoryStore> {
    PAGE.lock().expect("the page's runs").get(&run).cloned()
}

/// Let run `run`'s store go, by its owner (the run's page shows another run, or is let go):
/// the page's copy, the mesh worker's link to it ([`crate::mesh_worker::release_live`]), and
/// what is open of it here; on the web the mesh worker is told to close it too
/// ([`crate::mesh_worker::ToMesh::CloseLive`]).
pub fn release(run: u32) {
    {
        // (with the hold, so that an open keeping it meanwhile is let go too)
        let mut held = HELD.lock().expect("the runs held");
        held.remove(&run);
        PAGE.lock().expect("the page's runs").remove(&run);
    }
    crate::mesh_worker::release_live(run);
    close(run);
    #[cfg(target_arch = "wasm32")]
    if let Some(ask) = crate::mesh_worker::mesh_link() {
        let message = crate::bridge::encode(&crate::mesh_worker::ToMesh::CloseLive { run });
        wasm_bindgen_futures::spawn_local(async move {
            let _ = ask(message).await;
        });
    }
}

/// Let every run's store go (the page or its element is let go).
pub fn release_all() {
    let runs: Vec<u32> = PAGE
        .lock()
        .expect("the page's runs")
        .keys()
        .copied()
        .collect();
    let held: Vec<u32> = HELD
        .lock()
        .expect("the runs held")
        .iter()
        .copied()
        .collect();
    for run in runs
        .into_iter()
        .chain(held)
        .chain(crate::mesh_worker::live_runs())
    {
        release(run);
    }
    OPEN.lock().expect("the open stores").clear();
}

/// Close what is open here of run `run`'s store (its fields; the mesh worker's, as the page
/// asks: [`crate::mesh_worker::ToMesh::CloseLive`]).
pub fn close(run: u32) {
    OPEN.lock()
        .expect("the open stores")
        .retain(|(r, _), _| *r != run);
}

/// Where a reader reads the run's store: of its own memory, or asking the page.
type Reads = Option<crate::mesh_worker::ReadFn>;

/// The stores of the page's run open here, by run and by whether they read through the page;
/// the fields of each open, by name.
type Opened = std::collections::BTreeMap<
    (u32, bool),
    (Arc<ResultStore>, HashMap<String, Arc<dyn BrickSource>>),
>;

/// The stores of the page's run open here.
static OPEN: Mutex<Opened> = Mutex::new(std::collections::BTreeMap::new());

/// The runs whose stores are open here, each once (for tests: a run released is not among
/// them).
pub fn open_runs() -> Vec<u32> {
    let mut runs: Vec<u32> = OPEN
        .lock()
        .expect("the open stores")
        .keys()
        .map(|(run, _)| *run)
        .collect();
    runs.dedup();
    runs
}

/// The store of run `run` as this instance reads it: the page's own where it holds it, else
/// through `read`, which asks the page.
async fn result_store(run: u32, read: Reads) -> Result<Arc<ResultStore>, DataError> {
    let through_page = store_of(run).is_none();
    if let Some((store, _)) = OPEN
        .lock()
        .expect("the open stores")
        .get(&(run, through_page))
    {
        return Ok(store.clone());
    }
    let backing: Arc<dyn Store> = match (store_of(run), read) {
        (Some(store), _) => Arc::new(store),
        (None, Some(read)) => Arc::new(crate::mesh_worker::PageStore::new(run, read)),
        (None, None) => {
            return Err(DataError::Failed(
                "the run's store is gone: run it again".to_owned(),
            ));
        }
    };
    let store = Arc::new(ResultStore::open(backing).await.map_err(io_error)?);
    OPEN.lock()
        .expect("the open stores")
        .entry((run, through_page))
        .or_insert_with(|| (store.clone(), HashMap::new()));
    Ok(store)
}

/// An error of the store, as a read's.
fn io_error(e: voxstrata_io::IoError) -> DataError {
    match e {
        voxstrata_io::IoError::Data(e) => e,
        voxstrata_io::IoError::Contract(why) => DataError::Metadata(why),
    }
}

/// Field `field` of the store of run `run`, open here (read through `read` where this
/// instance does not hold the store).
pub async fn field(run: u32, field: &str, read: Reads) -> Result<LiveField, DataError> {
    let store = result_store(run, read).await?;
    let through_page = store_of(run).is_none();
    let held = OPEN
        .lock()
        .expect("the open stores")
        .get(&(run, through_page))
        .and_then(|(_, fields)| fields.get(field).cloned());
    let source = match held {
        Some(source) => source,
        None => {
            let source = store.field(field).await.map_err(io_error)?;
            if let Some((_, fields)) = OPEN
                .lock()
                .expect("the open stores")
                .get_mut(&(run, through_page))
            {
                fields.insert(field.to_owned(), source.clone());
            }
            source
        }
    };
    Ok(LiveField { store, source })
}

/// Brick `key` of field `field` of the store of run `run`, made here (the web build's mesh
/// worker: the render worker asks for it).
pub async fn brick(
    run: u32,
    field_name: &str,
    key: BrickKey,
    read: Reads,
) -> Result<Brick, DataError> {
    field(run, field_name, read).await?.brick_made(key).await
}

/// A field of the run's store, read again past what its copy of the root knew.
pub struct LiveField {
    store: Arc<ResultStore>,
    source: Arc<dyn BrickSource>,
}

impl LiveField {
    /// Field `field` of `store` (the page's own copy, which the window refreshes as the run
    /// writes).
    pub async fn of(store: Arc<ResultStore>, field: &str) -> Result<LiveField, DataError> {
        let source = store.field(field).await.map_err(io_error)?;
        Ok(LiveField { store, source })
    }

    /// Read the store's root again: the times written since this copy last read it.
    async fn refreshed(&self) -> Result<(), DataError> {
        self.store.refresh().await.map(|_| ()).map_err(io_error)
    }
}

impl BrickSource for LiveField {
    fn grid(&self) -> VolumeGrid {
        self.source.grid()
    }

    fn times(&self) -> u32 {
        self.source.times()
    }

    fn written(&self) -> u32 {
        self.source.written()
    }

    fn finest_level(&self, time: u32) -> u8 {
        self.source.finest_level(time)
    }

    fn extent_at(&self, time: u32) -> Option<[f32; 2]> {
        self.source.extent_at(time)
    }

    fn time_values(&self) -> Vec<f64> {
        self.source.time_values()
    }

    fn time_unit(&self) -> String {
        self.source.time_unit()
    }

    fn units(&self) -> String {
        self.source.units()
    }

    fn value_range(&self) -> [f32; 2] {
        self.source.value_range()
    }

    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        match self.source.brick(key) {
            Err(DataError::NotWritten) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    pollster::block_on(self.store.refresh()).map_err(io_error)?;
                    self.source.brick(key)
                }
                #[cfg(target_arch = "wasm32")]
                Err(DataError::NotWritten)
            }
            other => other,
        }
    }

    fn brick_async(&self, key: BrickKey) -> BoxFuture<'_, Result<Vec<f32>, DataError>> {
        Box::pin(async move {
            match self.source.brick_async(key).await {
                Err(DataError::NotWritten) => {
                    self.refreshed().await?;
                    self.source.brick_async(key).await
                }
                other => other,
            }
        })
    }

    fn brick_made(&self, key: BrickKey) -> BoxFuture<'_, Result<Brick, DataError>> {
        Box::pin(async move {
            match self.source.brick_made(key).await {
                Err(DataError::NotWritten) => {
                    self.refreshed().await?;
                    self.source.brick_made(key).await
                }
                other => other,
            }
        })
    }

    fn sample(
        &self,
        time: u32,
        level: u8,
        voxel: [u32; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        Box::pin(async move {
            match self.source.sample(time, level, voxel).await {
                Err(DataError::NotWritten) => {
                    self.refreshed().await?;
                    self.source.sample(time, level, voxel).await
                }
                other => other,
            }
        })
    }
}
