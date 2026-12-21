//! The fixed memory budgets of the renderer and its data.

use crate::{AdapterClass, Caps};

/// How much memory the renderer and the data layer may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgets {
    /// Bytes of the GPU brick atlas. The FEM surfaces' buffers count against it: the atlas is
    /// made as much smaller as they take ([`crate::Renderer::fem_bytes`],
    /// [`crate::Renderer::atlas_bytes`]), keeping a quarter of this at least.
    pub gpu_atlas_bytes: u64,
    /// Bytes of compressed chunks the host keeps.
    pub host_cache_bytes: u64,
    /// Bytes uploaded to the GPU in one frame.
    pub upload_bytes_per_frame: u64,
    /// Bytes of the tiles of slides on the GPU (beside the atlas), shared by the views showing
    /// a slide.
    pub gpu_slide_bytes: u64,
}

impl Budgets {
    /// The defaults for an adapter, natively or in the browser (`web`).
    pub fn for_caps(caps: &Caps, web: bool) -> Budgets {
        const MIB: u64 = 1 << 20;
        let (atlas, upload, slides) = match caps.class {
            AdapterClass::Discrete => (1024 * MIB, 64 * MIB, 256 * MIB),
            AdapterClass::Integrated | AdapterClass::Other => (512 * MIB, 32 * MIB, 256 * MIB),
            AdapterClass::Software => (128 * MIB, 16 * MIB, 64 * MIB),
        };
        let (atlas, upload, host) = if web {
            (atlas.min(512 * MIB), upload.min(32 * MIB), 1024 * MIB)
        } else {
            (atlas, upload, 2048 * MIB)
        };
        // The atlas is one 3D texture of r16float: it cannot be larger than the largest one.
        let dim = u64::from(caps.limits.max_texture_dimension_3d);
        Budgets {
            gpu_atlas_bytes: atlas.min(dim * dim * dim * 2),
            host_cache_bytes: host,
            upload_bytes_per_frame: upload,
            gpu_slide_bytes: slides,
        }
    }
}

/// The bytes the renderer holds on the GPU against the atlas's budget (the atlas texture and
/// the FEM surfaces' buffers) as it makes and drops them, and the most it held at once. A
/// buffer dropped is destroyed at once (freed when the GPU is done with the work before).
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Ledger {
    held: u64,
    peak: u64,
}

impl Ledger {
    /// `bytes` made.
    pub(crate) fn take(&mut self, bytes: u64) {
        self.held += bytes;
        self.peak = self.peak.max(self.held);
    }

    /// `bytes` dropped.
    pub(crate) fn give(&mut self, bytes: u64) {
        self.held = self.held.saturating_sub(bytes);
    }

    /// The most bytes held at once.
    pub(crate) fn peak(&self) -> u64 {
        self.peak
    }
}
