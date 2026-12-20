//! Contour lines of a 2D field: marching squares.

/// The segments of the contour lines at `levels` of `values` (`width` x `height`, x fastest):
/// sample (x, y) is at (x, y). A cell with a corner of NaN (no tissue) gives nothing; a cell
/// whose four sides are crossed (a saddle) joins the corners on the side of the value at its
/// centre.
pub fn contour_lines(
    values: &[f32],
    width: u32,
    height: u32,
    levels: &[f32],
) -> Vec<[[f32; 2]; 2]> {
    let mut out = Vec::new();
    if width < 2 || height < 2 {
        return out;
    }
    let value = |x: u32, y: u32| values[(x + width * y) as usize];
    for y in 0..height - 1 {
        for x in 0..width - 1 {
            // the corners in order around the cell
            let corners = [[x, y], [x + 1, y], [x + 1, y + 1], [x, y + 1]];
            let v = corners.map(|[cx, cy]| value(cx, cy));
            if v.iter().any(|v| v.is_nan()) {
                continue;
            }
            for &level in levels {
                let inside = v.map(|v| v < level);
                // side k joins corners k and k + 1
                let point = |k: usize| {
                    let (a, b) = (k, (k + 1) % 4);
                    let t = (level - v[a]) / (v[b] - v[a]);
                    let (pa, pb) = (corners[a].map(|c| c as f32), corners[b].map(|c| c as f32));
                    [pa[0] + t * (pb[0] - pa[0]), pa[1] + t * (pb[1] - pa[1])]
                };
                let crossed: Vec<usize> = (0..4)
                    .filter(|&k| inside[k] != inside[(k + 1) % 4])
                    .collect();
                match crossed.len() {
                    2 => out.push([point(crossed[0]), point(crossed[1])]),
                    4 => {
                        // a saddle: cut off the corners unlike the centre
                        let centre_inside = (v[0] + v[1] + v[2] + v[3]) / 4.0 < level;
                        for k in (0..4).filter(|&k| inside[k] != centre_inside) {
                            out.push([point((k + 3) % 4), point(k)]);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}
