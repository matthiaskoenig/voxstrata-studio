//! The flow's planes and lines, read off the frame for the presenter: a store's flow images are
//! opened once, then each plane or line set the panels lack is read from the bricks and handed
//! back.

use std::collections::HashMap;
use std::sync::Arc;

use voxstrata_doc::present::{FlowData, FlowImages, FlowWant, Presenter};
use voxstrata_io::result5::ResultStore;
use voxstrata_pipeline::arrows::{FLOW_SEEDS, FLOW_STEPS, lines_from_slice, seeds};
use voxstrata_pipeline::slice::read_slice;

use crate::reads::Reads;

/// A read's result: of which store (its epoch), what was asked for, what was found.
type Found = (u32, FlowWant, Result<FlowData, String>);

/// The reads of the flow.
#[derive(Default)]
pub struct FlowHost {
    epoch: u32,
    images: Reads<(u32, FlowImages)>,
    reads: Reads<Found>,
}

impl FlowHost {
    /// Open the flow images of `store` (none: the dataset has no store) for the presenter.
    pub fn open(&mut self, store: Option<Arc<ResultStore>>) {
        self.epoch += 1;
        let Some(store) = store else {
            return;
        };
        let epoch = self.epoch;
        self.images.spawn(async move {
            let names: Vec<String> = store.images().iter().map(|i| i.name.clone()).collect();
            let mut opened = HashMap::new();
            for name in names.iter().filter(|n| {
                *n == "pressure" || n.starts_with("velocity_") || n.starts_with("flux.")
            }) {
                if let Ok(source) = store.field(name).await {
                    opened.insert(name.clone(), source);
                }
            }
            (epoch, FlowImages::of(&names, |n| opened.get(n).cloned()))
        });
    }

    /// Give `presenter` what arrived; read what it asks for. What could not be read, said.
    pub fn update(&mut self, presenter: &mut Presenter) -> Vec<String> {
        let mut failed = Vec::new();
        for (epoch, images) in self.images.take() {
            if epoch == self.epoch {
                presenter.set_flow(images);
            }
        }
        for (epoch, want, found) in self.reads.take() {
            match found {
                Ok(data) if epoch == self.epoch => presenter.set_flow_data(&want, data),
                Ok(_) => {}
                Err(e) if epoch == self.epoch => failed.push(format!(
                    "The flow of {} could not be read: {e}",
                    match &want {
                        FlowWant::Pressure(_) => "the pressure",
                        FlowWant::Vectors(_) | FlowWant::Lines { .. } => "the vectors",
                    }
                )),
                Err(_) => {}
            }
        }
        let images = presenter.flow_images().clone();
        for want in presenter.take_flow_wants() {
            let epoch = self.epoch;
            let images = images.clone();
            self.reads.spawn(async move {
                let found = read(&images, &want).await;
                (epoch, want, found)
            });
        }
        failed
    }

    /// Whether reads are on their way.
    pub fn busy(&self) -> bool {
        self.images.in_flight() > 0 || self.reads.in_flight() > 0
    }
}

/// Read `want` from `images`.
async fn read(images: &FlowImages, want: &FlowWant) -> Result<FlowData, String> {
    let field = |key: &str| {
        std::iter::once(images.velocity.as_ref())
            .flatten()
            .chain(&images.fluxes)
            .find(|f| f.key == key)
            .ok_or_else(|| format!("the store has no {key}"))
    };
    match want {
        FlowWant::Pressure(k) => {
            let source = images
                .pressure
                .as_ref()
                .ok_or("the store has no pressure")?;
            let values = read_slice(source.as_ref(), k.time, k.level, k.axis, k.position_um())
                .await
                .map_err(|e| e.to_string())?;
            Ok(FlowData::Pressure(Arc::new(values)))
        }
        FlowWant::Vectors(k) => {
            let values = field(&k.image)?
                .source
                .read_slice(k.time, k.level, k.axis, k.position_um())
                .await
                .map_err(|e| e.to_string())?;
            Ok(FlowData::Vectors(Arc::new(values)))
        }
        FlowWant::Lines { plane, in_plane } => {
            let source = &field(&plane.image)?.source;
            let grid = source.x.grid();
            let from = seeds(&grid, plane.axis, plane.position_um() as f32, FLOW_SEEDS);
            let lines = lines_from_slice(
                source,
                plane.time,
                plane.level,
                &from,
                FLOW_STEPS,
                in_plane.then_some(plane.axis),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(FlowData::Lines(Arc::from(lines)))
        }
    }
}
