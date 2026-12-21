//! The points of a link (`?pins=`) pinned: each of the store's dimension, located on a mesh
//! where the mesh is held, and each one not pinned said in a toast.

use voxstrata_doc::LINK_POINT_REACH;
use voxstrata_doc::present::PointsWant;
use voxstrata_ui::widgets::ToastKind;

use super::Studio;
use crate::pins::{MAX_PINS, PinRefused};
use crate::probe::Readable;

/// The points of a link being located on the mesh: each with what the link wrote.
pub(super) type LinkPoints = Vec<(String, [f64; 3])>;

impl Studio {
    /// Pin the points of a link (`?pins=`, each of 2 or 3 coordinates) after those pinned. A
    /// point of the other dimension than the store's, one off the mesh (off the grid), and one
    /// beyond the eighth are not pinned, each said.
    pub(super) fn pin_link_points(&mut self, points: &[Vec<f64>]) {
        let dim = if self.store_3d() { 3 } else { 2 };
        let z = self.store_bounds().0.z;
        let mut kept: LinkPoints = Vec::new();
        for p in points {
            let named = p
                .iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            if p.len() != dim {
                self.tell_link_point(
                    &named,
                    &format!("it has {} coordinates, and the store is {dim}D", p.len()),
                );
                continue;
            }
            let at = [p[0], p[1], if dim == 3 { p[2] } else { f64::from(z) }];
            kept.push((named, at));
        }
        match self.readable() {
            Readable::Mesh(mesh) => {
                // each read within the link's rounding of where it was pinned
                let want = PointsWant {
                    points: kept.iter().map(|(_, at)| *at).collect(),
                    picked: vec![Some(LINK_POINT_REACH); kept.len()],
                    ..PointsWant::default()
                };
                self.points.link.spawn(async move {
                    let read = mesh.reader.read_points(&want).await;
                    (kept, read.map(|r| r.on_mesh))
                });
            }
            Readable::Bricks { .. } => {
                let on = vec![true; kept.len()];
                self.pin_located(kept, &on);
            }
        }
    }

    /// Pin the points of a link `points` located, each `on` the mesh or not.
    fn pin_located(&mut self, points: LinkPoints, on: &[bool]) {
        for ((named, at), &on) in points.into_iter().zip(on) {
            let result = if on {
                self.points
                    .pins
                    .add_picked(at, LINK_POINT_REACH)
                    .map(|_| ())
            } else {
                Err(PinRefused::OffTheMesh)
            };
            let why = match result {
                Ok(()) => continue,
                Err(PinRefused::Ninth) => format!("at most {MAX_PINS} points are pinned"),
                Err(PinRefused::OffTheMesh) => "it is off the mesh".to_owned(),
                Err(_) => "it is off the grid".to_owned(),
            };
            self.tell_link_point(&named, &why);
        }
    }

    /// Say that the point `named` of a link was not pinned, and `why`.
    fn tell_link_point(&mut self, named: &str, why: &str) {
        self.toasts.add(
            &self.ctx,
            ToastKind::Warning,
            format!("{} point {named} was not pinned: {why}.", self.given.of()),
            6.0,
        );
    }

    /// Pin the points of links located since the last frame.
    pub(super) fn pin_link_points_located(&mut self) {
        for (located, on) in self.points.link.take() {
            match on {
                Ok(on) => self.pin_located(located, &on),
                Err(e) => {
                    for (named, _) in located {
                        let said = format!(
                            "{} point {named} was not pinned. {}",
                            self.given.of(),
                            voxstrata_doc::said::unread("Its place on the mesh", &e)
                        );
                        self.toasts.add(&self.ctx, ToastKind::Warning, said, 6.0);
                    }
                }
            }
        }
    }
}
