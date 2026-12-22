//! The pixels of a screenshot the browser took (a PNG of 8-bit RGB or RGBA, not interlaced, as
//! Chrome writes them): what a check reads of the picture the reader sees.

use std::io::Read;

/// A picture: its width and height, and its pixels' RGBA, row by row.
pub struct Picture {
    /// Its width, px.
    pub width: usize,
    /// Its height, px.
    pub height: usize,
    /// RGBA, 4 bytes a pixel.
    pub rgba: Vec<u8>,
}

impl Picture {
    /// The pixel at (x, y).
    pub fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let i = 4 * (y * self.width + x);
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// The colour most pixels of the box (x0, y0)-(x1, y1) have (a view's background, where
    /// its data fills less than half of it).
    pub fn commonest(&self, [x0, y0, x1, y1]: [usize; 4]) -> [u8; 4] {
        let mut counts = std::collections::HashMap::new();
        for y in y0..y1.min(self.height) {
            for x in x0..x1.min(self.width) {
                *counts.entry(self.at(x, y)).or_insert(0u32) += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|&(_, n)| n)
            .map_or([0; 4], |(c, _)| c)
    }
}

/// The picture of the PNG `bytes`; why not, where it is not one this reads.
pub fn read(bytes: &[u8]) -> Result<Picture, String> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.get(..8) != Some(&SIGNATURE[..]) {
        return Err("not a PNG".into());
    }
    let (mut at, mut size, mut channels) = (8, None, 0);
    let mut data = Vec::new();
    while at + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = &bytes[at + 4..at + 8];
        let body = bytes
            .get(at + 8..at + 8 + len)
            .ok_or("a PNG chunk past its end")?;
        match kind {
            b"IHDR" => {
                let w = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
                let h = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;
                let (depth, colour, interlace) = (body[8], body[9], body[12]);
                channels = match colour {
                    2 => 3,
                    6 => 4,
                    _ => return Err(format!("a PNG of colour type {colour}")),
                };
                if depth != 8 || interlace != 0 {
                    return Err(format!("a PNG of depth {depth}, interlace {interlace}"));
                }
                size = Some((w, h));
            }
            b"IDAT" => data.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        at += 12 + len;
    }
    let (width, height) = size.ok_or("a PNG without its header")?;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&data[..])
        .read_to_end(&mut raw)
        .map_err(|e| format!("a PNG's data: {e}"))?;
    let stride = width * channels;
    if raw.len() < height * (stride + 1) {
        return Err("a PNG's data is short".into());
    }
    let mut rows = vec![0u8; height * stride];
    for y in 0..height {
        let filter = raw[y * (stride + 1)];
        let line = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        let (done, rest) = rows.split_at_mut(y * stride);
        let up = if y == 0 {
            None
        } else {
            Some(&done[(y - 1) * stride..])
        };
        let row = &mut rest[..stride];
        for i in 0..stride {
            let a = if i >= channels { row[i - channels] } else { 0 };
            let b = up.map_or(0, |u| u[i]);
            let c = if i >= channels {
                up.map_or(0, |u| u[i - channels])
            } else {
                0
            };
            row[i] = line[i].wrapping_add(match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => paeth(a, b, c),
                f => return Err(format!("a PNG row of filter {f}")),
            });
        }
    }
    let rgba = if channels == 4 {
        rows
    } else {
        rows.chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect()
    };
    Ok(Picture {
        width,
        height,
        rgba,
    })
}

/// PNG's Paeth predictor.
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (a, b, c) = (i16::from(a), i16::from(b), i16::from(c));
    let p = a + b - c;
    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}
