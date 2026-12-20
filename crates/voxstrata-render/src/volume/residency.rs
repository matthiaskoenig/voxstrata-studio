//! Which bricks a view needs, and where the atlas keeps them.

use std::collections::HashMap;

use std::hash::Hash;

use glam::Vec3;

use super::{BrickKey, VolumeGrid};
use crate::{Camera, Projection};

/// A level is refined while its voxels project to more than this many pixels.
const PIXELS_PER_VOXEL: f32 = 1.0;

/// The bricks a view of `grid` at `time` needs, coarse to fine, at most `max_bricks`: every brick
/// of the coarsest level in the view, and each refined to its children while its voxels project
/// to more than a pixel. A brick's parent is always in the list (drawn while it loads).
pub fn select_bricks(
    grid: &VolumeGrid,
    camera: &Camera,
    viewport: (u32, u32),
    time: u32,
    max_bricks: usize,
) -> Vec<BrickKey> {
    let aspect = viewport.0 as f32 / viewport.1.max(1) as f32;
    let view_proj = camera.view_proj(aspect);
    let pixels_per_unit_at_1 = match camera.projection {
        Projection::Perspective { fov_y, .. } => viewport.1 as f32 / (2.0 * (fov_y / 2.0).tan()),
        Projection::Orthographic { height, .. } => viewport.1 as f32 / height,
    };
    let perspective = matches!(camera.projection, Projection::Perspective { .. });
    // projected size in pixels of a voxel of `level` at the brick's nearest point
    let voxel_pixels = |key: &BrickKey| {
        let (lo, hi) = grid.brick_bounds(key.level, key.brick);
        let nearest = camera.eye.clamp(lo, hi);
        let distance = if perspective {
            (nearest - camera.eye).length().max(1e-6)
        } else {
            1.0
        };
        grid.voxel_size_at(key.level.into()) * pixels_per_unit_at_1 / distance
    };
    let visible = |key: &BrickKey| {
        let (lo, hi) = grid.brick_bounds(key.level, key.brick);
        in_frustum(&view_proj, lo, hi)
    };

    let top = grid.levels.saturating_sub(1) as u8;
    let [bx, by, bz] = grid.bricks(top.into());
    let mut frontier: Vec<BrickKey> = Vec::new();
    for z in 0..bz {
        for y in 0..by {
            for x in 0..bx {
                let key = BrickKey {
                    time,
                    level: top,
                    brick: [x, y, z],
                };
                if visible(&key) {
                    frontier.push(key);
                }
            }
        }
    }
    let mut selected = Vec::new();
    // level by level, coarse to fine; within a level, the largest projected voxels first
    while !frontier.is_empty() {
        frontier.sort_by(|a, b| voxel_pixels(b).total_cmp(&voxel_pixels(a)));
        let mut next = Vec::new();
        for key in frontier {
            if selected.len() >= max_bricks {
                return selected;
            }
            selected.push(key);
            if key.level > 0 && voxel_pixels(&key) > PIXELS_PER_VOXEL {
                let child_level = key.level - 1;
                let limit = grid.bricks(child_level.into());
                for dz in 0..2 {
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let c = [
                                key.brick[0] * 2 + dx,
                                key.brick[1] * 2 + dy,
                                key.brick[2] * 2 + dz,
                            ];
                            if c[0] < limit[0] && c[1] < limit[1] && c[2] < limit[2] {
                                let child = BrickKey {
                                    time,
                                    level: child_level,
                                    brick: c,
                                };
                                if visible(&child) {
                                    next.push(child);
                                }
                            }
                        }
                    }
                }
            }
        }
        frontier = next;
    }
    selected
}

/// Whether an axis-aligned box can be in the view (clip-space test of its corners per plane).
fn in_frustum(view_proj: &glam::Mat4, lo: Vec3, hi: Vec3) -> bool {
    let corners: Vec<glam::Vec4> = (0..8)
        .map(|i| {
            let p = Vec3::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            );
            *view_proj * p.extend(1.0)
        })
        .collect();
    // outside if all corners are beyond one plane: x < -w, x > w, y < -w, y > w, z < 0, z > w
    let planes: [fn(&glam::Vec4) -> bool; 6] = [
        |c| c.x < -c.w,
        |c| c.x > c.w,
        |c| c.y < -c.w,
        |c| c.y > c.w,
        |c| c.z < 0.0,
        |c| c.z > c.w,
    ];
    !planes.iter().any(|outside| corners.iter().all(outside))
}

/// A slot given to a brick, and the brick it replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation<K = BrickKey> {
    /// The atlas slot.
    pub slot: u32,
    /// The brick that held it before, if any.
    pub evicted: Option<K>,
}

/// The atlas slots: which brick each holds and when it was last used; some may be withheld
/// (their bytes lent to other data on the GPU), so that fewer bricks are held.
#[derive(Debug, Clone)]
pub struct SlotAllocator<K = BrickKey> {
    slots: Vec<Option<(K, u64)>>,
    index: HashMap<K, u32>,
    withheld: u32,
}

impl<K: Copy + Eq + Hash> SlotAllocator<K> {
    /// An allocator of `capacity` slots, all free.
    pub fn new(capacity: u32) -> SlotAllocator<K> {
        SlotAllocator {
            slots: vec![None; capacity as usize],
            index: HashMap::new(),
            withheld: 0,
        }
    }

    /// The number of slots.
    pub fn capacity(&self) -> u32 {
        self.slots.len() as u32
    }

    /// The number of slots bricks may hold: those not withheld.
    pub fn usable(&self) -> u32 {
        self.capacity() - self.withheld
    }

    /// Withhold `n` slots (at most all of them) from the bricks: the least recently used bricks
    /// past the slots left are evicted, and returned.
    pub fn withhold(&mut self, n: u32) -> Vec<K> {
        self.withheld = n.min(self.capacity());
        let excess = self.index.len().saturating_sub(self.usable() as usize);
        if excess == 0 {
            return Vec::new();
        }
        // least recently used first, then by slot
        let mut held: Vec<(u64, usize, K)> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, s)| s.map(|(k, used)| (used, slot, k)))
            .collect();
        held.sort_unstable_by_key(|&(used, slot, _)| (used, slot));
        held.truncate(excess);
        held.into_iter()
            .map(|(_, _, k)| {
                self.remove(k);
                k
            })
            .collect()
    }

    /// The slot holding `key`.
    pub fn get(&self, key: K) -> Option<u32> {
        self.index.get(&key).copied()
    }

    /// Mark `key` used in `frame`.
    pub fn touch(&mut self, key: K, frame: u64) {
        if let Some(&slot) = self.index.get(&key)
            && let Some(entry) = &mut self.slots[slot as usize]
        {
            entry.1 = frame;
        }
    }

    /// A slot for `key` in `frame`: a free one while fewer than the usable slots hold bricks,
    /// else the least recently used one not used in `frame`; `None` when every brick held is of
    /// this frame (or no slot is usable).
    pub fn insert(&mut self, key: K, frame: u64) -> Option<Allocation<K>> {
        if let Some(slot) = self.get(key) {
            self.touch(key, frame);
            return Some(Allocation {
                slot,
                evicted: None,
            });
        }
        let free = (self.index.len() < self.usable() as usize)
            .then(|| self.slots.iter().position(Option::is_none))
            .flatten();
        let slot = match free {
            Some(free) => free,
            None => {
                let (i, _) = self
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| s.map(|(_, used)| (i, used)))
                    .filter(|(_, used)| *used < frame)
                    .min_by_key(|(_, used)| *used)?;
                i
            }
        };
        let evicted = self.slots[slot].map(|(k, _)| k);
        if let Some(old) = evicted {
            self.index.remove(&old);
        }
        self.slots[slot] = Some((key, frame));
        self.index.insert(key, slot as u32);
        Some(Allocation {
            slot: slot as u32,
            evicted,
        })
    }

    /// Free the slot of `key`; the slot it held.
    pub fn remove(&mut self, key: K) -> Option<u32> {
        let slot = self.index.remove(&key)?;
        self.slots[slot as usize] = None;
        Some(slot)
    }

    /// The bricks held, with their slots.
    pub fn resident(&self) -> impl Iterator<Item = (K, u32)> + '_ {
        self.index.iter().map(|(k, s)| (*k, *s))
    }
}
