//! The cell a point lies in: a uniform grid of buckets over the mesh's box lists the cells whose
//! boxes meet each bucket, and the cells of the point's bucket are tested exactly, in ascending
//! order. This scan of the bucket replaces a walk from cell to cell: it is as exact, and it finds
//! the cell wherever the mesh is not convex. A cell with a vertex that is not finite is in no
//! bucket, so it holds no point.
//!
//! The test decides with exact orientation predicates ([`robust`]), so a point on a face, an edge
//! or a vertex the cells share belongs to exactly one of them: a point on the plane of a face
//! counts as moved by an infinitesimal step along (1, d, d^2) (d infinitesimal too), which no
//! face contains (symbolic perturbation). Every cell decides a point on a shared face the same
//! way, so the cells own disjoint parts of the mesh that leave no gap. A point on the outer
//! boundary of the mesh that the step moves out of it is given to the first cell that holds it.

use robust::{Coord, Coord3D, orient2d, orient3d};

use super::FemMesh;

/// A uniform grid of buckets over the box of a mesh, each listing the cells whose boxes meet it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BucketGrid {
    /// The lower and the upper corner of the box the buckets cover, the mesh's.
    pub bounds: [[f64; 3]; 2],
    /// The edges of a bucket in um (1 along an axis the box is flat in).
    pub size: [f64; 3],
    /// The buckets per axis.
    pub dims: [u32; 3],
    /// Where the cells of each bucket start in `cells` (x fastest), and after the last bucket
    /// where they end: those of bucket `b` are `cells[start[b]..start[b + 1]]`.
    pub start: Vec<u32>,
    /// The cells of each bucket, ascending.
    pub cells: Vec<u32>,
}

impl BucketGrid {
    /// The buckets of `mesh`: about one per cell, cubes as near as the box allows.
    fn new(mesh: &FemMesh) -> BucketGrid {
        let bounds = mesh.bounds();
        let extent = [0, 1, 2].map(|a| bounds[1][a] - bounds[0][a]);
        let spanned: Vec<f64> = extent.iter().copied().filter(|&e| e > 0.0).collect();
        let edge = if spanned.is_empty() {
            1.0
        } else {
            let measure: f64 = spanned.iter().product();
            (measure / mesh.cells.len().max(1) as f64).powf(1.0 / spanned.len() as f64)
        };
        let dims = extent.map(|e| {
            if e > 0.0 {
                ((e / edge).ceil() as u32).clamp(1, 1024)
            } else {
                1
            }
        });
        let size = [0, 1, 2].map(|a| {
            if extent[a] > 0.0 {
                extent[a] / f64::from(dims[a])
            } else {
                1.0
            }
        });
        let mut grid = BucketGrid {
            bounds,
            size,
            dims,
            start: Vec::new(),
            cells: Vec::new(),
        };
        // the range of buckets per axis of each cell's box
        let corners = mesh.corners();
        // (none for a cell with a vertex that is not finite, or none at all)
        let ranges: Vec<Option<[[u32; 3]; 2]>> = mesh
            .cells
            .iter()
            .map(|cell| {
                let mut lo = [f64::INFINITY; 3];
                let mut hi = [f64::NEG_INFINITY; 3];
                for &v in &cell[..corners] {
                    let p = mesh.vertices.get(v as usize)?;
                    if !p.iter().all(|x| x.is_finite()) {
                        return None;
                    }
                    for a in 0..3 {
                        lo[a] = lo[a].min(p[a]);
                        hi[a] = hi[a].max(p[a]);
                    }
                }
                let [i, j, k] = [0, 1, 2].map(|a| grid.axis(a, lo[a]));
                let [x, y, z] = [0, 1, 2].map(|a| grid.axis(a, hi[a]));
                Some([[i?, j?, k?], [x?, y?, z?]])
            })
            .collect();
        let buckets = dims.iter().map(|&d| d as usize).product::<usize>();
        let mut count = vec![0usize; buckets + 1];
        let each = |r: &[[u32; 3]; 2], f: &mut dyn FnMut(usize)| {
            for k in r[0][2]..=r[1][2] {
                for j in r[0][1]..=r[1][1] {
                    for i in r[0][0]..=r[1][0] {
                        f(grid.index([i, j, k]));
                    }
                }
            }
        };
        for r in ranges.iter().flatten() {
            each(r, &mut |b| count[b + 1] += 1);
        }
        for b in 0..buckets {
            count[b + 1] += count[b];
        }
        let mut cells = vec![0u32; count[buckets]];
        let mut next = count.clone();
        for (c, r) in ranges.iter().enumerate() {
            let Some(r) = r else {
                continue;
            };
            each(r, &mut |b| {
                cells[next[b]] = c as u32;
                next[b] += 1;
            });
        }
        grid.start = count
            .into_iter()
            .map(|s| u32::try_from(s).expect("fewer than 2^32 bucket entries"))
            .collect();
        grid.cells = cells;
        grid
    }

    /// The bucket along axis `a` of coordinate `x`; `None` outside the box (or NaN).
    fn axis(&self, a: usize, x: f64) -> Option<u32> {
        if !(x >= self.bounds[0][a] && x <= self.bounds[1][a]) {
            return None;
        }
        let i = ((x - self.bounds[0][a]) / self.size[a]).floor() as u32;
        Some(i.min(self.dims[a] - 1))
    }

    fn index(&self, [i, j, k]: [u32; 3]) -> usize {
        i as usize + self.dims[0] as usize * (j as usize + self.dims[1] as usize * k as usize)
    }

    /// The bucket holding `p`; `None` outside the box. A point on the side of two buckets is in
    /// the upper one (but at the upper side of the box).
    pub fn bucket(&self, p: [f64; 3]) -> Option<usize> {
        let [i, j, k] = [
            self.axis(0, p[0])?,
            self.axis(1, p[1])?,
            self.axis(2, p[2])?,
        ];
        Some(self.index([i, j, k]))
    }

    /// The cells listed in the buckets that the box of `reach` about `p` meets, each once,
    /// ascending: every cell whose box comes within `reach` of `p` (none where the box misses
    /// the mesh's).
    fn cells_near(&self, p: [f64; 3], reach: f64) -> Vec<u32> {
        let mut range = [[0u32; 3]; 2];
        for a in 0..3 {
            let (lo, hi) = (p[a] - reach, p[a] + reach);
            let [b0, b1] = self.bounds.map(|b| b[a]);
            if !(hi >= b0 && lo <= b1) {
                return Vec::new();
            }
            range[0][a] = self.axis(a, lo.max(b0)).unwrap_or(0);
            range[1][a] = self.axis(a, hi.min(b1)).unwrap_or(self.dims[a] - 1);
        }
        let mut cells = Vec::new();
        for k in range[0][2]..=range[1][2] {
            for j in range[0][1]..=range[1][1] {
                for i in range[0][0]..=range[1][0] {
                    cells.extend_from_slice(self.cells_of(self.index([i, j, k])));
                }
            }
        }
        cells.sort_unstable();
        cells.dedup();
        cells
    }

    /// The cells whose boxes meet bucket `bucket`, ascending.
    pub fn cells_of(&self, bucket: usize) -> &[u32] {
        &self.cells[self.start[bucket] as usize..self.start[bucket + 1] as usize]
    }
}

/// The float32 steps of a mesh's largest coordinate a point picked on its surface may lie off
/// it by its position's rounding ([`Locator::pick_reach`]).
pub const PICK_ROUNDING_STEPS: f64 = 16.0;

/// Finds the cell a point lies in and its barycentric weights.
#[derive(Clone, Debug)]
pub struct Locator {
    dim: u8,
    vertices: Vec<[f64; 3]>,
    cells: Vec<[u32; 4]>,
    grid: BucketGrid,
}

/// The sign of `x`: -1, 0 or 1.
fn sign(x: f64) -> i8 {
    i8::from(x > 0.0) - i8::from(x < 0.0)
}

fn c2(p: [f64; 3], a: usize, b: usize) -> Coord<f64> {
    Coord { x: p[a], y: p[b] }
}

fn c3(p: [f64; 3]) -> Coord3D<f64> {
    Coord3D {
        x: p[0],
        y: p[1],
        z: p[2],
    }
}

/// The side of the plane through `a`, `b`, `c` that `p` is on, as `orient3d` signs it; on the
/// plane, `perturbed` gives the side of `p` moved along (1, d, d^2), and 0 without it.
fn side3(a: [f64; 3], b: [f64; 3], c: [f64; 3], p: [f64; 3], perturbed: bool) -> i8 {
    let s = sign(orient3d(c3(a), c3(b), c3(c), c3(p)));
    if s != 0 || !perturbed {
        return s;
    }
    // orient3d(a, b, c, p) is -n . (p - a) with n = (b - a) x (c - a): along the step it changes
    // by the sign of -n . (1, d, d^2), the first component of n that is not 0, negated; each
    // component exactly, as the orientation of the projections
    for (u, v) in [(1, 2), (2, 0), (0, 1)] {
        let n = sign(orient2d(c2(a, u, v), c2(b, u, v), c2(c, u, v)));
        if n != 0 {
            return -n;
        }
    }
    0
}

/// The side of the line through `a`, `b` that `p` is on, as `orient2d` signs it; on the line,
/// `perturbed` gives the side of `p` moved along (1, d), and 0 without it.
fn side2(a: [f64; 3], b: [f64; 3], p: [f64; 3], perturbed: bool) -> i8 {
    let s = sign(orient2d(c2(a, 0, 1), c2(b, 0, 1), c2(p, 0, 1)));
    if s != 0 || !perturbed {
        return s;
    }
    // orient2d(a, b, p) is (b - a) x (p - a): along the step it changes by (b - a) x (1, d)
    if a[1] != b[1] {
        sign(a[1] - b[1])
    } else {
        sign(b[0] - a[0])
    }
}

fn det3(u: [f64; 3], v: [f64; 3], w: [f64; 3]) -> f64 {
    u[0] * (v[1] * w[2] - v[2] * w[1]) - u[1] * (v[0] * w[2] - v[2] * w[0])
        + u[2] * (v[0] * w[1] - v[1] * w[0])
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

impl Locator {
    /// The locator of `mesh` (it keeps a copy of the vertices and cells).
    pub fn new(mesh: &FemMesh) -> Locator {
        Locator {
            dim: mesh.dim,
            vertices: mesh.vertices.clone(),
            cells: mesh.cells.clone(),
            grid: BucketGrid::new(mesh),
        }
    }

    /// How far off the mesh a point picked on its drawn surface may lie, in um: the pick's own
    /// `error` (of the depth it was unprojected from, which grows with the camera's distance:
    /// [`voxstrata_render::Hit::error`]) and its position's float32 rounding at the
    /// mesh's scale, [`PICK_ROUNDING_STEPS`] of its largest coordinate.
    /// [`Locator::locate_near`] reads a picked point within it.
    pub fn pick_reach(&self, error: f64) -> f64 {
        let [lo, hi] = self.grid.bounds;
        let largest = (0..3)
            .map(|a| lo[a].abs().max(hi[a].abs()))
            .fold(0.0, f64::max);
        let rounding = f64::from(f32::EPSILON) * PICK_ROUNDING_STEPS * largest;
        let reach = rounding + error.max(0.0);
        if reach.is_finite() { reach } else { 0.0 }
    }

    /// The vertices of cell `cell` (a triangle's fourth is not one).
    pub fn cell(&self, cell: u32) -> [u32; 4] {
        self.cells[cell as usize]
    }

    /// The buckets of the cells.
    pub fn grid(&self) -> &BucketGrid {
        &self.grid
    }

    /// The point a 2D mesh is tested at: in its plane.
    fn in_plane(&self, p: [f64; 3]) -> [f64; 3] {
        if self.dim == 2 {
            [p[0], p[1], self.grid.bounds[0][2]]
        } else {
            p
        }
    }

    /// The cell `p` lies in, with its barycentric weights (a triangle's fourth is 0); `None` off
    /// the mesh. In 2D, z is not looked at. A point on cells' shared faces, edges or vertices is
    /// in the one cell that [`Locator::owns`] it; a point on the outer boundary is in the first
    /// cell holding it.
    pub fn locate(&self, p: [f64; 3]) -> Option<(u32, [f64; 4])> {
        let q = self.in_plane(p);
        let cells = self.grid.cells_of(self.grid.bucket(q)?);
        let cell = cells
            .iter()
            .copied()
            .find(|&c| self.inside(c, q, true))
            .or_else(|| cells.iter().copied().find(|&c| self.inside(c, q, false)))?;
        Some((cell, self.weights(cell, q)))
    }

    /// The cell `p` lies in ([`Locator::locate`]), or where none holds it, the cell nearest
    /// beside it within `reach` um (a point picked on the mesh's surface, a little off it by
    /// the float32 of the pick: [`Locator::pick_reach`]), its weights clamped to the cell (none
    /// negative, summing to 1). Every cell whose box comes within `reach` of `p` is looked at,
    /// across the buckets it lists in; a cell's distance is how far `p` lies beyond the
    /// farthest of its faces' planes. `None` farther off.
    pub fn locate_near(&self, p: [f64; 3], reach: f64) -> Option<(u32, [f64; 4])> {
        if let Some(found) = self.locate(p) {
            return Some(found);
        }
        if reach.is_nan() || reach <= 0.0 {
            return None;
        }
        let q = self.in_plane(p);
        let corners = if self.dim == 2 { 3 } else { 4 };
        let (cell, weights, _) = self
            .grid
            .cells_near(q, reach)
            .into_iter()
            .map(|c| {
                let w = self.weights(c, q);
                (c, w, self.beyond(c, &w))
            })
            .filter(|(_, w, d)| w[..corners].iter().all(|x| x.is_finite()) && *d <= reach)
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let mut clamped = weights.map(|w| w.max(0.0));
        clamped[corners..].iter_mut().for_each(|w| *w = 0.0);
        let total: f64 = clamped.iter().sum();
        Some((cell, clamped.map(|w| w / total)))
    }

    /// How far a point of barycentric weights `w` in cell `cell` lies beyond the farthest of
    /// the cell's faces' planes (0 inside): a weight is the point's distance from the plane of
    /// the face opposite its corner over the corner's height above it.
    fn beyond(&self, cell: u32, w: &[f64; 4]) -> f64 {
        let c = self.cells[cell as usize];
        let height = |k: usize| -> f64 {
            if self.dim == 2 {
                let v = [0, 1, 2].map(|i| self.vertices[c[i] as usize]);
                let (a, b) = (v[(k + 1) % 3], v[(k + 2) % 3]);
                let area2 =
                    ((b[0] - a[0]) * (v[k][1] - a[1]) - (b[1] - a[1]) * (v[k][0] - a[0])).abs();
                area2 / ((b[0] - a[0]).hypot(b[1] - a[1]))
            } else {
                let v = c.map(|i| self.vertices[i as usize]);
                let (a, b, cc) = (v[(k + 1) % 4], v[(k + 2) % 4], v[(k + 3) % 4]);
                let (u, s) = (sub(b, a), sub(cc, a));
                let n = [
                    u[1] * s[2] - u[2] * s[1],
                    u[2] * s[0] - u[0] * s[2],
                    u[0] * s[1] - u[1] * s[0],
                ];
                det3(u, s, sub(v[k], a)).abs() / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
            }
        };
        let corners = if self.dim == 2 { 3 } else { 4 };
        (0..corners)
            .filter(|&k| w[k] < 0.0)
            .map(|k| -w[k] * height(k))
            .fold(0.0, f64::max)
    }

    /// Whether cell `cell` owns `p`: `p` is inside it, or on a face whose other side the step
    /// along (1, d, d^2) leaves. Of the cells sharing a face, an edge or a vertex, exactly one
    /// owns a point on it. In 2D, z is not looked at.
    pub fn owns(&self, cell: u32, p: [f64; 3]) -> bool {
        self.inside(cell, self.in_plane(p), true)
    }

    /// Whether `p` is inside cell `cell`: on the inner side of each face, a face's plane counting
    /// as inside unless `perturbed` decides it. A cell without volume holds nothing.
    fn inside(&self, cell: u32, p: [f64; 3], perturbed: bool) -> bool {
        let c = self.cells[cell as usize];
        if self.dim == 2 {
            let v = [0, 1, 2].map(|k| self.vertices[c[k] as usize]);
            (0..3).all(|k| {
                let (a, b, o) = (v[(k + 1) % 3], v[(k + 2) % 3], v[k]);
                let inner = side2(a, b, o, false);
                inner != 0 && {
                    let s = side2(a, b, p, perturbed);
                    s == inner || s == 0
                }
            })
        } else {
            let v = c.map(|k| self.vertices[k as usize]);
            (0..4).all(|k| {
                let (a, b, cc, o) = (v[(k + 1) % 4], v[(k + 2) % 4], v[(k + 3) % 4], v[k]);
                let inner = side3(a, b, cc, o, false);
                inner != 0 && {
                    let s = side3(a, b, cc, p, perturbed);
                    s == inner || s == 0
                }
            })
        }
    }

    /// The point of cell `cell` at the barycentric `weights` (a triangle's fourth is not
    /// looked at): where [`Locator::locate`] and [`Locator::locate_near`] place a point, in or
    /// on the mesh.
    pub fn point(&self, cell: u32, weights: [f64; 4]) -> [f64; 3] {
        let c = self.cells[cell as usize];
        let corners = if self.dim == 2 { 3 } else { 4 };
        let mut p = [0.0; 3];
        for k in 0..corners {
            let v = self.vertices[c[k] as usize];
            for a in 0..3 {
                p[a] += weights[k] * v[a];
            }
        }
        p
    }

    /// The barycentric weights of `p` in cell `cell`.
    fn weights(&self, cell: u32, p: [f64; 3]) -> [f64; 4] {
        let c = self.cells[cell as usize];
        if self.dim == 2 {
            let [a, b, cc] = [0, 1, 2].map(|k| self.vertices[c[k] as usize]);
            let area = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
                (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
            };
            let total = area(a, b, cc);
            [
                area(p, b, cc) / total,
                area(a, p, cc) / total,
                area(a, b, p) / total,
                0.0,
            ]
        } else {
            let v = c.map(|k| self.vertices[k as usize]);
            let volume = |q: [[f64; 3]; 4]| det3(sub(q[1], q[0]), sub(q[2], q[0]), sub(q[3], q[0]));
            let total = volume(v);
            [0, 1, 2, 3].map(|k| {
                let mut q = v;
                q[k] = p;
                volume(q) / total
            })
        }
    }
}
