//! The iso-surfaces the panels want, built off the frame: natively on a thread of their own, in
//! the browser as tasks of its event loop; each result handed back to the window to upload.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::present::IsoWant;
use voxstrata_pipeline::iso::{IsoBuilder, IsoResult};

/// A surface built, or why it could not be.
pub type Built = (IsoWant, Result<IsoResult, DataError>);

/// A surface to build (by the thread of the native build).
#[cfg(not(target_arch = "wasm32"))]
type Job = (IsoWant, Arc<dyn BrickSource>, u32);

/// The builder of the window's iso-surfaces and the surfaces asked for and not yet back.
pub struct IsoJobs {
    builder: Arc<IsoBuilder>,
    pending: Vec<IsoWant>,
    results: Receiver<Built>,
    #[cfg(not(target_arch = "wasm32"))]
    jobs: Sender<Job>,
    #[cfg(target_arch = "wasm32")]
    sender: Sender<Built>,
}

impl IsoJobs {
    /// Jobs on `builder`.
    pub fn new(builder: IsoBuilder) -> IsoJobs {
        let builder = Arc::new(builder);
        let (sender, results) = channel::<Built>();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (jobs, queue) = channel::<Job>();
            let worker = builder.clone();
            std::thread::Builder::new()
                .name("iso-surfaces".into())
                .spawn(move || {
                    for (want, source, budget) in queue {
                        let result = pollster::block_on(
                            worker.surface(&source, want.time, want.lod, want.value, budget),
                        );
                        if sender.send((want, result)).is_err() {
                            break;
                        }
                    }
                })
                .expect("a thread for the iso-surfaces");
            IsoJobs {
                builder,
                pending: Vec::new(),
                results,
                jobs,
            }
        }
        #[cfg(target_arch = "wasm32")]
        IsoJobs {
            builder,
            pending: Vec::new(),
            results,
            sender,
        }
    }

    /// Build the surface of `want` from `source`, at most `budget` triangles, unless it is on its
    /// way.
    pub fn ask(&mut self, want: &IsoWant, source: Arc<dyn BrickSource>, budget: u32) {
        if self.pending.contains(want) {
            return;
        }
        self.pending.push(want.clone());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = self.jobs.send((want.clone(), source, budget));
        }
        #[cfg(target_arch = "wasm32")]
        {
            let (builder, sender, want) = (self.builder.clone(), self.sender.clone(), want.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let result = builder
                    .surface(&source, want.time, want.lod, want.value, budget)
                    .await;
                let _ = sender.send((want, result));
            });
        }
    }

    /// Whether surfaces are on their way.
    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// The surfaces built since the last call.
    pub fn take(&mut self) -> Vec<Built> {
        let built: Vec<Built> = self.results.try_iter().collect();
        self.pending
            .retain(|p| !built.iter().any(|(want, _)| want == p));
        built
    }

    /// The builder.
    pub fn builder(&self) -> &IsoBuilder {
        &self.builder
    }
}
