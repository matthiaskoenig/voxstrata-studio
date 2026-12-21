//! The cell locator: the cell a point lies in and its barycentric weights, exactly one cell for a
//! point on the faces, edges and vertices the cells share.

use voxstrata_data::mesh::{FemMesh, Locator, NO_INDEX};

/// The six tetrahedra of the Kuhn split of each cube of an `n` grid of cubes of edge `h` from
/// `origin` (the cubes `skip` leaves out), each of positive volume.
fn cubes(n: [u32; 3], h: f64, origin: [f64; 3], skip: impl Fn([u32; 3]) -> bool) -> FemMesh {
    let index = |i: u32, j: u32, k: u32| i + (n[0] + 1) * (j + (n[1] + 1) * k);
    let mut vertices = Vec::new();
    for k in 0..=n[2] {
        for j in 0..=n[1] {
            for i in 0..=n[0] {
                vertices.push([0, 1, 2].map(|a| origin[a] + h * f64::from([i, j, k][a])));
            }
        }
    }
    let mut cells = Vec::new();
    let mut element = Vec::new();
    let paths = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                if skip([i, j, k]) {
                    continue;
                }
                for path in paths {
                    let mut at = [i, j, k];
                    let mut cell = [index(at[0], at[1], at[2]); 4];
                    for (s, axis) in path.into_iter().enumerate() {
                        at[axis] += 1;
                        cell[s + 1] = index(at[0], at[1], at[2]);
                    }
                    if volume(&vertices, cell) < 0.0 {
                        cell.swap(2, 3);
                    }
                    cells.push(cell);
                    element.push(u64::from(i + n[0] * (j + n[1] * k)));
                }
            }
        }
    }
    FemMesh {
        dim: 3,
        vertices,
        cells,
        element,
        cell_tags: Vec::new(),
        facet_tags: Vec::new(),
    }
}

/// The two triangles (counterclockwise) of each square of an `n` grid of squares of edge `h`.
fn squares(n: [u32; 2], h: f64, origin: [f64; 2]) -> FemMesh {
    let index = |i: u32, j: u32| i + (n[0] + 1) * j;
    let mut vertices = Vec::new();
    for j in 0..=n[1] {
        for i in 0..=n[0] {
            vertices.push([
                origin[0] + h * f64::from(i),
                origin[1] + h * f64::from(j),
                0.0,
            ]);
        }
    }
    let mut cells = Vec::new();
    for j in 0..n[1] {
        for i in 0..n[0] {
            let [a, b, c, d] = [
                index(i, j),
                index(i + 1, j),
                index(i + 1, j + 1),
                index(i, j + 1),
            ];
            cells.push([a, b, c, NO_INDEX]);
            cells.push([a, c, d, NO_INDEX]);
        }
    }
    FemMesh {
        dim: 2,
        element: (0..cells.len() as u64).collect(),
        vertices,
        cells,
        cell_tags: Vec::new(),
        facet_tags: Vec::new(),
    }
}

fn volume(v: &[[f64; 3]], c: [u32; 4]) -> f64 {
    let [a, b, cc, d] = c.map(|i| v[i as usize]);
    let e = |p: [f64; 3]| [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let (u, w, x) = (e(b), e(cc), e(d));
    u[0] * (w[1] * x[2] - w[2] * x[1]) - u[1] * (w[0] * x[2] - w[2] * x[0])
        + u[2] * (w[0] * x[1] - w[1] * x[0])
}

/// The point the weights `w` of `cell` give.
fn point_of(mesh: &FemMesh, cell: u32, w: [f64; 4]) -> [f64; 3] {
    let c = mesh.cells[cell as usize];
    let corners = if c[3] == NO_INDEX { 3 } else { 4 };
    let mut p = [0.0; 3];
    for (k, &v) in c.iter().take(corners).enumerate() {
        for a in 0..3 {
            p[a] += w[k] * mesh.vertices[v as usize][a];
        }
    }
    p
}

/// `p` locates into the one cell that owns it, with weights that give it back.
fn check(mesh: &FemMesh, locator: &Locator, p: [f64; 3]) -> u32 {
    let (cell, w) = locator.locate(p).unwrap_or_else(|| panic!("{p:?} locates"));
    let owners: Vec<u32> = (0..mesh.cells.len() as u32)
        .filter(|&c| locator.owns(c, p))
        .collect();
    assert_eq!(owners, [cell], "the owners of {p:?}");
    assert!(w.iter().all(|&w| w >= -1e-12), "{p:?}: {w:?}");
    assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12, "{p:?}: {w:?}");
    let back = point_of(mesh, cell, w);
    let q = if mesh.dim == 2 { [p[0], p[1], 0.0] } else { p };
    for a in 0..3 {
        assert!((back[a] - q[a]).abs() < 1e-9, "{p:?} came back as {back:?}");
    }
    // the same cell every time
    assert_eq!(locator.locate(p).map(|(c, _)| c), Some(cell));
    cell
}

#[test]
fn the_locator_finds_the_cell_and_weights_of_a_point() {
    let h = 2.5;
    let origin = [1.0, -3.0, 0.5];
    let mesh = cubes([3, 3, 2], h, origin, |_| false);
    let locator = Locator::new(&mesh);
    // the centroid of each cell is in that cell, with the weights a quarter each
    for (c, cell) in mesh.cells.iter().enumerate() {
        let mut p = [0.0; 3];
        for &v in cell {
            for a in 0..3 {
                p[a] += mesh.vertices[v as usize][a] / 4.0;
            }
        }
        let (found, w) = locator.locate(p).unwrap();
        assert_eq!(found, c as u32);
        for w in w {
            assert!((w - 0.25).abs() < 1e-12, "{w}");
        }
    }
    // every vertex, edge midpoint and face centre of the lattice inside the mesh: on the faces,
    // edges and vertices the cells share, exactly one cell owns the point
    for k in 1..4 {
        for j in 1..6 {
            for i in 1..6 {
                let p = [
                    origin[0] + h * f64::from(i) / 2.0,
                    origin[1] + h * f64::from(j) / 2.0,
                    origin[2] + h * f64::from(k) / 2.0,
                ];
                check(&mesh, &locator, p);
            }
        }
    }
    // points in general position, and on the diagonal planes inside the cubes
    let mut seed = 7u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    for _ in 0..500 {
        let u = [next(), next(), next()];
        check(
            &mesh,
            &locator,
            [
                origin[0] + 3.0 * h * u[0],
                origin[1] + 3.0 * h * u[1],
                origin[2] + 2.0 * h * u[2],
            ],
        );
        let t = next();
        check(
            &mesh,
            &locator,
            [
                origin[0] + h * (1.0 + t),
                origin[1] + h * (1.0 + t),
                origin[2] + h * u[2],
            ],
        );
    }
    // a point on the boundary of the mesh locates too
    let (corner, _) = locator
        .locate(mesh.vertices[mesh.vertices.len() - 1])
        .unwrap();
    assert!(mesh.cells[corner as usize].contains(&(mesh.vertices.len() as u32 - 1)));
    assert!(
        locator
            .locate([origin[0] + 3.0 * h, origin[1] + h, origin[2] + h])
            .is_some()
    );

    // 2D: three weights and a 0, z ignored
    let mesh = squares([4, 3], 1.5, [-2.0, 1.0]);
    let locator = Locator::new(&mesh);
    for j in 1..6 {
        for i in 1..8 {
            let p = [-2.0 + 0.75 * f64::from(i), 1.0 + 0.75 * f64::from(j), 9.0];
            check(&mesh, &locator, p);
            assert_eq!(locator.locate(p).unwrap().1[3], 0.0);
        }
    }
    for _ in 0..200 {
        check(
            &mesh,
            &locator,
            [-2.0 + 6.0 * next(), 1.0 + 4.5 * next(), 0.0],
        );
    }
}

#[test]
fn a_point_off_the_mesh_locates_nowhere() {
    // an L: the cube at (1, 1, 0) is not meshed
    let mesh = cubes([2, 2, 1], 1.0, [0.0; 3], |c| c == [1, 1, 0]);
    let locator = Locator::new(&mesh);
    assert_eq!(mesh.bounds(), [[0.0; 3], [2.0, 2.0, 1.0]]);
    for p in [
        [-0.1, 0.5, 0.5],
        [0.5, 0.5, 1.000001],
        [3.0, 3.0, 3.0],
        [1.5, 1.5, 0.5],
        [1.000001, 1.5, 0.2],
        [f64::NAN, 0.5, 0.5],
    ] {
        assert_eq!(locator.locate(p), None, "{p:?}");
    }
    // its inner corner is on the mesh
    assert!(locator.locate([1.0, 1.5, 0.5]).is_some());
    let mesh = squares([2, 2], 1.0, [0.0, 0.0]);
    assert_eq!(Locator::new(&mesh).locate([2.5, 1.0, 0.0]), None);
    let empty = FemMesh {
        dim: 3,
        ..FemMesh::default()
    };
    assert_eq!(Locator::new(&empty).locate([0.0; 3]), None);
}

#[test]
fn a_point_just_off_the_surface_locates_near_it_within_the_slack() {
    // an L: the cube at (1, 1, 0) is not meshed
    let mesh = cubes([2, 2, 1], 1.0, [0.0; 3], |c| c == [1, 1, 0]);
    let locator = Locator::new(&mesh);
    // on the mesh: as locate
    let p = [0.3, 0.6, 0.2];
    assert_eq!(locator.locate_near(p, 0.01), locator.locate(p));
    // a picked point a little off an outer face and off the inner corner's face: in the cell
    // beside, its weights clamped to it
    for p in [
        [0.5, 0.5, 1.000_001],
        [1.000_001, 1.5, 0.2],
        [-1e-6, 0.4, 0.7],
    ] {
        assert_eq!(locator.locate(p), None, "{p:?}");
        let (cell, w) = locator.locate_near(p, 0.01).expect("near the surface");
        assert!(w.iter().all(|&x| x >= 0.0), "{w:?}");
        assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12, "{w:?}");
        let on = point_of(&mesh, cell, w);
        let d = (0..3).map(|a| (on[a] - p[a]).powi(2)).sum::<f64>().sqrt();
        assert!(d < 1e-5, "{p:?} put at {on:?}");
        // no slack: off the mesh
        assert_eq!(locator.locate_near(p, 0.0), None);
    }
    // farther off: off the mesh
    for p in [[0.5, 0.5, 1.1], [1.5, 1.5, 0.5], [3.0, 3.0, 3.0]] {
        assert_eq!(locator.locate_near(p, 0.01), None, "{p:?}");
    }
}

#[test]
fn a_vertex_that_is_not_finite_leaves_its_cells_out() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut mesh = cubes([2, 1, 1], 1.0, [0.0; 3], |_| false);
        // the far corner (2, 1, 1)
        let far = mesh.vertices.len() - 1;
        mesh.vertices[far] = [bad, 1.0, 1.0];
        // the box of the finite vertices
        assert_eq!(mesh.bounds(), [[0.0; 3], [2.0, 1.0, 1.0]]);
        let locator = Locator::new(&mesh);
        // the first cube has no such vertex
        let (cell, _) = locator.locate([0.25, 0.5, 0.75]).unwrap();
        assert!(!mesh.cells[cell as usize].contains(&(far as u32)));
        // no cell with the vertex holds a point
        for p in [[1.9, 0.9, 0.95], [1.5, 0.5, 0.5], [bad, 1.0, 1.0]] {
            if let Some((cell, _)) = locator.locate(p) {
                assert!(!mesh.cells[cell as usize].contains(&(far as u32)), "{p:?}");
            }
        }
    }
}

#[test]
fn the_summary_holds_the_median_edge_of_the_cells() {
    // each cube's six tetrahedra have three edges of the cube's, two of a face's diagonal and
    // one of its own: the median (the lower of the middle two) is the cube's edge
    let mesh = cubes([3, 2, 2], 2.5, [0.0; 3], |_| false);
    assert_eq!(mesh.summary().edge, 2.5);
    let flat = squares([4, 3], 1.5, [0.0; 2]);
    assert_eq!(flat.summary().edge, 1.5);
    // an edge to a vertex that is not finite is not one
    let mut broken = cubes([1, 1, 1], 2.0, [0.0; 3], |_| false);
    broken.vertices[7] = [f64::NAN, 0.0, 0.0];
    assert!(broken.summary().edge.is_finite());
    assert_eq!(FemMesh::default().summary().edge, 0.0);
}

#[test]
fn a_point_just_past_a_face_on_a_bucket_boundary_locates_in_the_cell_beside_it() {
    // three cubes along x of which the middle one is not meshed: 12 tetrahedra over a box of
    // 3 x 1 x 1 make buckets of 0.6 along x (5 x 2 x 2)
    let mut mesh = cubes([3, 1, 1], 1.0, [0.0; 3], |c| c == [1, 0, 0]);
    // the first cube's far face just below the bucket boundary at x = 1.2
    let face = 1.2 - 1e-9;
    for v in &mut mesh.vertices {
        if v[0] == 1.0 {
            v[0] = face;
        }
    }
    let locator = Locator::new(&mesh);
    let p = [1.2 + 1e-9, 0.4, 0.7];
    let grid = locator.grid();
    // the point's bucket, past the boundary, lists no cell: the face's cells are in the one
    // below
    let bucket = grid.bucket(p).expect("in the box");
    assert_ne!(Some(bucket), grid.bucket([face, 0.4, 0.7]));
    assert!(
        grid.cells_of(bucket).is_empty(),
        "{:?}",
        grid.cells_of(bucket)
    );
    assert_eq!(locator.locate(p), None);
    // 2e-9 off the face: in the first cube, put on its face
    let (cell, w) = locator.locate_near(p, 1e-6).expect("near the face");
    let on = point_of(&mesh, cell, w);
    assert!((on[0] - face).abs() < 1e-12, "{p:?} put at {on:?}");
    assert!(
        (on[1] - p[1]).abs() < 1e-8 && (on[2] - p[2]).abs() < 1e-8,
        "{on:?}"
    );
}

#[test]
fn a_pick_reads_within_its_float32_error_and_no_farther() {
    // cubes of 10 um far from the origin: the float32 of a picked point there is coarse
    let mesh = cubes([4, 3, 2], 10.0, [5000.0, -3000.0, 200.0], |_| false);
    let locator = Locator::new(&mesh);
    // a pick whose depth's error is 0.02 um (a camera far out)
    let depth = 0.02;
    let reach = locator.pick_reach(depth);
    // float32 steps of the largest coordinate (5040 um: 0.6 nm a step), and the pick's error
    let eps = f64::from(f32::EPSILON);
    let step = eps * 5040.0;
    assert!(
        reach >= 8.0 * step + depth,
        "{reach} um: at least 8 steps of {step} and the pick's {depth}"
    );
    assert!(reach <= 0.05, "{reach} um: well below a cell of 10 um");
    // a pick with no error of its own (computed) still reads within its rounding
    assert!(locator.pick_reach(0.0) >= 8.0 * step);
    // on the top face's float32 a few steps off, and off by the depth's error: read, on the
    // face
    let top = 220.0;
    for off in [step, 4.0 * step, depth] {
        let p = [5015.0, -2985.0, top + off];
        assert_eq!(locator.locate(p), None);
        let (cell, w) = locator
            .locate_near(p, reach)
            .expect("within the pick's error");
        assert!((point_of(&mesh, cell, w)[2] - top).abs() < 1e-9);
    }
    // clearly off (a fortieth of a cell, and a tenth): refused
    for off in [0.25, 1.0] {
        let p = [5015.0, -2985.0, top + off];
        assert_eq!(locator.locate_near(p, reach), None, "{off} um off");
    }
}

#[test]
fn a_point_located_is_placed_in_or_on_the_mesh() {
    // far from the origin, where float32 is coarse
    let mesh = cubes([2, 2, 1], 10.0, [5000.0, -3000.0, 700.0], |c| {
        c == [1, 1, 0]
    });
    let locator = Locator::new(&mesh);
    // a point in the mesh is placed where it is
    let p = [5003.0, -2994.0, 702.0];
    let (cell, w) = locator.locate(p).expect("in the mesh");
    let at = locator.point(cell, w);
    assert!((0..3).all(|a| (at[a] - p[a]).abs() < 1e-9), "{at:?}");
    // a point picked beside the surface is placed on it: found again with no error of a pick,
    // and still after a link wrote it to a tenth of a um
    for p in [
        [5005.0, -2995.0, 710.4],
        [5010.3, -2985.0, 702.0],
        [4999.7, -2996.0, 707.0],
    ] {
        assert_eq!(locator.locate(p), None, "{p:?}");
        let (cell, w) = locator.locate_near(p, 0.5).expect("near the surface");
        let at = locator.point(cell, w);
        assert_eq!(at, point_of(&mesh, cell, w));
        assert!(
            locator.locate_near(at, locator.pick_reach(0.0)).is_some(),
            "{p:?} placed at {at:?}"
        );
        let linked = at.map(|c| (c * 10.0).round() / 10.0);
        assert!(
            locator
                .locate_near(linked, locator.pick_reach(0.087))
                .is_some(),
            "{p:?} placed at {at:?}, linked at {linked:?}"
        );
        // the point as picked is not: the link's reach does not hold the pick's error
        assert_eq!(locator.locate_near(p, locator.pick_reach(0.087)), None);
    }
    // a 2D mesh places a point in its plane
    let mesh = squares([2, 2], 10.0, [100.0, 200.0]);
    let locator = Locator::new(&mesh);
    let (cell, w) = locator.locate([103.0, 214.0, 55.0]).expect("in the mesh");
    let at = locator.point(cell, w);
    assert!((at[0] - 103.0).abs() < 1e-9 && (at[1] - 214.0).abs() < 1e-9 && at[2] == 0.0);
}
