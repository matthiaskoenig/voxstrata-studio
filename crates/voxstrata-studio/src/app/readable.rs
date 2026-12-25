//! What the window's probe and time courses read ([`Readable`]): the variables the panels show,
//! each once, and the store's perfusion; of a mesh, read where the mesh is held.

use voxstrata_data::mesh::MeshVarKind;

use super::Studio;
use crate::probe::{BrickFlow, MeshPoints, MeshProbeVar, Readable};

impl Studio {
    /// The variables the panels show, each once.
    fn shown_variables(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for panel in &self.doc.panels {
            if !out.contains(&panel.variable) {
                out.push(panel.variable.clone());
            }
        }
        out
    }

    /// What the probe and the courses read: the variables the panels show, each once, and the
    /// store's perfusion. Of a mesh, read where the mesh is held (nothing in a page whose mesh
    /// worker did not start).
    pub(super) fn readable(&self) -> Readable {
        let names = self.shown_variables();
        if let Some(source) = self.dataset.mesh() {
            let Some(reader) = crate::mesh::resampler(&self.dataset, self.mesh_jobs.as_ref())
            else {
                return Readable::Bricks {
                    vars: Vec::new(),
                    flow: BrickFlow::default(),
                };
            };
            let vars = names
                .iter()
                .filter_map(|name| {
                    let v = self.presenter.mesh_var(name)?;
                    Some(MeshProbeVar {
                        name: name.clone(),
                        key: v.key(),
                        units: v.units.clone(),
                    })
                })
                .collect();
            let flow = source
                .variables()
                .into_iter()
                .find(|v| v.kind == MeshVarKind::Pressure)
                .map(|v| MeshProbeVar {
                    name: v.name.clone(),
                    key: v.key(),
                    units: v.units,
                });
            return Readable::Mesh(MeshPoints {
                source,
                vars,
                reader,
                flow,
            });
        }
        let vars = names
            .iter()
            .filter_map(|n| Some((n.clone(), self.presenter.source(n)?.clone())))
            .collect();
        let images = self.presenter.flow_images();
        let flow = BrickFlow {
            pressure: images.pressure.clone(),
            velocity: images
                .velocity
                .as_ref()
                .map(|v| v.source.components().map(|c| c.clone())),
        };
        Readable::Bricks { vars, flow }
    }
}
