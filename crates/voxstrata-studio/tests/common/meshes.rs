//! Meshes as `voxstrata mesh` writes them, made by a test: a hexagonal lobule around its vein, flat
//! or as high as is asked for.

use serde_json::{Value, json};

/// The radius of the vein, and of the hexagon around it, um.
const VEIN: f64 = 30.0;
const LOBULE: f64 = 300.0;

/// The mesh of the lobule with `rings` rings of 6 `sixths` cells (two triangles, or six
/// tetrahedra, each), its walls called `vein` and `edge`, and its tissue `tissue`; in 3D `height`
/// um high, in as many layers as rings.
pub fn lobule(rings: usize, sixths: usize, height: Option<f64>, vein: &str, edge: &str) -> Value {
    let around = 6 * sixths;
    let layers = if height.is_some() { rings } else { 0 };
    let mut vertices = Vec::new();
    for layer in 0..=layers {
        for ring in 0..=rings {
            for k in 0..around {
                let turn = k as f64 / around as f64 * std::f64::consts::TAU;
                // (a side of the hexagon is straight)
                let within = turn % (std::f64::consts::TAU / 6.0) - std::f64::consts::TAU / 12.0;
                let far = LOBULE * (std::f64::consts::TAU / 12.0).cos() / within.cos();
                let radius = VEIN + (far - VEIN) * (ring as f64 / rings as f64).powf(1.3);
                let (x, y) = (radius * turn.cos(), radius * turn.sin());
                vertices.push(match height {
                    Some(height) => {
                        vec![x, y, height * layer as f64 / layers as f64]
                    }
                    None => vec![x, y],
                });
            }
        }
    }
    let at = |layer: usize, ring: usize, k: usize| {
        ((layer * (rings + 1) + ring) * around + k % around) as u32
    };
    let sorted = |mut facet: Vec<u32>| {
        facet.sort_unstable();
        facet
    };
    let (mut cells, mut facets, mut facet_tags) = (Vec::new(), Vec::new(), Vec::new());
    for ring in 0..rings {
        for k in 0..around {
            let quad = |layer: usize| {
                [(ring, k), (ring + 1, k), (ring + 1, k + 1), (ring, k + 1)]
                    .map(|(ring, k)| at(layer, ring, k))
            };
            if height.is_none() {
                let [a, b, c, d] = quad(0);
                cells.extend([vec![a, b, c], vec![a, c, d]]);
                continue;
            }
            for layer in 0..layers {
                let ([a, b, c, d], [e, f, g, h]) = (quad(layer), quad(layer + 1));
                // (six around the diagonal from a to g: the faces of neighbours meet)
                for [p, q] in [[b, c], [c, d], [d, h], [h, e], [e, f], [f, b]] {
                    cells.push(vec![a, p, q, g]);
                }
            }
        }
    }
    for k in 0..around {
        for (tag, ring) in [(0, 0), (1, rings)] {
            let [p, q] = [at(0, ring, k), at(0, ring, k + 1)];
            if height.is_none() {
                facets.push(sorted(vec![p, q]));
                facet_tags.push(tag);
            }
            for layer in 0..layers {
                let [a, b] = [at(layer, ring, k), at(layer, ring, k + 1)];
                let [c, d] = [at(layer + 1, ring, k), at(layer + 1, ring, k + 1)];
                // (the diagonal of a side goes from the first corner at the bottom)
                facets.extend([sorted(vec![a, b, d]), sorted(vec![a, d, c])]);
                facet_tags.extend([tag, tag]);
            }
        }
    }
    let dim = if height.is_some() { 3 } else { 2 };
    let tags = json!([
        {"name": vein, "value": 1, "dim": dim - 1},
        {"name": edge, "value": 1, "dim": dim - 1},
        {"name": "tissue", "value": 1, "dim": dim},
    ]);
    let cell_tags = vec![2; cells.len()];
    match dim {
        2 => json!({
            "tags": tags, "vertices": vertices, "triangles": cells, "triangle_tags": cell_tags,
            "edges": facets, "edge_tags": facet_tags,
        }),
        _ => json!({
            "tags": tags, "vertices": vertices, "tetrahedra": cells, "tetrahedron_tags": cell_tags,
            "faces": facets, "face_tags": facet_tags,
        }),
    }
}
