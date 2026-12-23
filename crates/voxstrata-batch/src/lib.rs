//! `voxstrata-batch`: pictures and movies of a document, with no window system (design,
//! "Deployment modes"). A frame is drawn at `Quality::Final`: the bricks, surfaces, flow and
//! lumen values the document's panels need are read until none is missing, then the picture is
//! read back, so frames are complete and repeatable. Studio's exports call the same code.

pub mod movie;

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use futures_util::FutureExt;
use voxstrata_data::mesh::MeshSource;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::Document;
use voxstrata_doc::present::{
    Clearance, FlowImages, IsoDrawn, IsoWant, Look, MeshUpdate, Presenter, Sources, VesselTrees,
    ViewPort, fem_refusal, mesh_images,
};
use voxstrata_io::Opened;
use voxstrata_io::result5::ResultStore;
use voxstrata_kernels::Kernels;
use voxstrata_pipeline::iso::{IsoBuilder, triangle_limit};
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker};
use voxstrata_render::volume::{Brick, BrickKey, VolumeGrid, VolumeLimits};
use voxstrata_render::{Gpu, MeshId, RenderScene, Renderer, Tube, VolumeId};

pub use movie::{MovieOutput, frames_dir, movie, movie_of};

/// The rounds of reading and drawing a frame may take before it counts as unable to settle.
const MAX_ROUNDS: usize = 4096;

/// Why a picture or a movie could not be made.
#[derive(Debug)]
pub enum BatchError {
    /// The document is not one: the field at fault and why.
    Document(String),
    /// Its data could not be opened or read.
    Data(String),
    /// No GPU, or the GPU failed.
    Gpu(String),
    /// The frame never settled (a brick that cannot be read keeps it waiting).
    NotSettled(String),
    /// A file could not be written, or ffmpeg failed.
    Output(String),
}

impl fmt::Display for BatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BatchError::Document(why) => write!(f, "the document: {why}"),
            BatchError::Data(why) => write!(f, "the data: {why}"),
            BatchError::Gpu(why) => write!(f, "the GPU: {why}"),
            BatchError::NotSettled(why) => write!(f, "the frame did not settle: {why}"),
            BatchError::Output(why) => write!(f, "the output: {why}"),
        }
    }
}

impl std::error::Error for BatchError {}

/// Why a document of a geometry store is not drawn here.
pub const GEOMETRY_REFUSED: &str = "the store is a geometry store (geometry/1), which voxstrata-batch \
     does not draw yet: open it in Voxstrata Studio, alone or over the result of its model";

/// A document from its JSON (`view/1`); an error names the field at fault.
pub fn parse_document(text: &str) -> Result<Document, BatchError> {
    let doc: Document =
        serde_json::from_str(text).map_err(|e| BatchError::Document(e.to_string()))?;
    if doc.panels.is_empty() {
        return Err(BatchError::Document(
            "panels: a document has at least one panel".into(),
        ));
    }
    Ok(doc)
}

/// The document of the JSON file at `path`.
pub fn read_document(path: &Path) -> Result<Document, BatchError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| BatchError::Document(format!("{}: {e}", path.display())))?;
    parse_document(&text)
}

use voxstrata_doc::present::linear;

/// The look of a picture made outside Studio: Studio's dark theme (its views' background, the
/// bounds' grey and the tags' colours).
pub fn theme_look() -> Look {
    Look {
        background: linear(0x0b0c0e),
        bounds: Some(linear(0x5a616a)),
        ..Look::default()
    }
}

/// The look of a picture of a volume of `grid` made outside Studio ([`theme_look`]).
pub fn default_look(grid: &VolumeGrid) -> Look {
    let mut look = theme_look();
    look.volume.density = voxstrata_doc::present::volume_density(grid);
    look
}

/// Open the store a document names (`source.store`: a path or a URL), of either kind.
pub async fn open_store(doc: &Document) -> Result<Opened, BatchError> {
    use voxstrata_doc::Source;
    let url = match &doc.source {
        Some(Source::Store { url, .. }) => url.clone(),
        Some(Source::Server { .. }) => {
            return Err(BatchError::Document(
                "source: a server is not a store; name one of its stores (source.store)".into(),
            ));
        }
        None => return Err(BatchError::Document("source: missing".into())),
    };
    let store: Arc<dyn voxstrata_io::zarr3::Store> =
        if url.starts_with("http://") || url.starts_with("https://") {
            Arc::new(voxstrata_io::zarr3::HttpStore::new(&url, None))
        } else {
            let path = url.strip_prefix("file://").unwrap_or(&url);
            Arc::new(voxstrata_io::zarr3::FsStore::new(Path::new(path)))
        };
    voxstrata_io::open_any(store)
        .await
        .map_err(|e| BatchError::Data(format!("{url}: {e}")))
}

/// The flow images of `store` (pressure, velocity, fluxes, the tags and the domain), opened.
pub async fn flow_images(store: &ResultStore) -> FlowImages {
    let names: Vec<String> = store.images().iter().map(|i| i.name.clone()).collect();
    let mut opened = HashMap::new();
    for name in names.iter().filter(|n| FlowImages::is_flow(n)) {
        if let Ok(source) = store.field(name).await {
            opened.insert(name.clone(), source);
        }
    }
    FlowImages::of(&names, &store.tags(), |n| opened.get(n).cloned())
}

/// A brick read: its volume, key, and texels with their guide.
type Read = (VolumeId, BrickKey, Brick);

/// A tile of a picture: the panel and where it is (x, y, width, height in pixels).
pub type Tile = (usize, [u32; 4]);

/// The panels of a picture `size` pixels large: in rows of at most ceil(sqrt(n)), the rows as
/// tall as each other, the tiles of a row as wide as each other, covering it all.
pub fn tiles(panels: usize, size: [u32; 2]) -> Vec<Tile> {
    let n = panels.max(1);
    let cols = (n as f64).sqrt().ceil() as usize;
    let rows = n.div_ceil(cols);
    let mut out = Vec::new();
    for r in 0..rows {
        let in_row = (n - r * cols).min(cols);
        let y0 = size[1] * r as u32 / rows as u32;
        let y1 = size[1] * (r as u32 + 1) / rows as u32;
        for c in 0..in_row {
            let x0 = size[0] * c as u32 / in_row as u32;
            let x1 = size[0] * (c as u32 + 1) / in_row as u32;
            out.push((r * cols + c, [x0, y0, x1 - x0, y1 - y0]));
        }
    }
    out
}

/// What a batch run tells as it goes (`--json`: a line each).
pub type Progress<'a> = dyn FnMut(usize, usize) + 'a;

/// A document's data on a GPU, ready to draw frames of.
pub struct Batch {
    gpu: Gpu,
    doc: Document,
    store: Option<Arc<ResultStore>>,
    renderer: Renderer,
    presenter: Presenter,
    iso: IsoBuilder,
    triangle_limit: u32,
    ids: HashMap<String, VolumeId>,
    sources: HashMap<String, Arc<dyn BrickSource>>,
    iso_meshes: Vec<(IsoWant, MeshId)>,
    next_mesh: MeshId,
    lumen: HashMap<VolumeId, u32>,
    flow_opened: bool,
    levels: Vec<u8>,
    /// The mesh store shown and its maker (none: a voxel store).
    mesh: Option<(Arc<dyn MeshSource>, Arc<MeshMaker>)>,
    /// The pieces of the mesh made which its wants name.
    mesh_kept: voxstrata_doc::present::MeshKept,
    /// The bands each panel's slice leaves clear (a window's overlays), points; none given:
    /// [`ViewPort::CLEAR`].
    clears: Vec<Clearance>,
    /// Whether the samples of the images' values were taken (they say which are drawn in log).
    sampled: bool,
    /// The slide drawn under the data, whose tiles are read as the frames show them.
    slide: Option<(voxstrata_render::SlideId, Arc<voxstrata_io::slide::Slide>)>,
}

/// Whether two surfaces wanted are the same.
fn same_iso(a: &IsoWant, b: &IsoWant) -> bool {
    (&a.variable, a.time, a.lod, a.value.to_bits())
        == (&b.variable, b.time, b.lod, b.value.to_bits())
}

/// The pieces of the vessel trees `v` as tubes (their values not known yet).
pub fn tubes_of(v: &voxstrata_io::result5::Vessels) -> Vec<Tube> {
    (0..v.radius.len())
        .map(|i| Tube {
            a: glam::Vec3::from(v.start[i]),
            b: glam::Vec3::from(v.end[i]),
            radius: v.radius[i],
            tree: v.tree[i],
            value: f32::NAN,
        })
        .collect()
}

impl Batch {
    /// The document's data, from the store it names.
    pub async fn open(gpu: &Gpu, doc: &Document) -> Result<Batch, BatchError> {
        let store = match open_store(doc).await? {
            Opened::Voxels(store) => store,
            Opened::Mesh(store) => {
                let vessels = store.vessels().map(|v| (tubes_of(v), v.trees.clone()));
                let mut batch = Batch::with_mesh(gpu, doc, store, None)?;
                if let Some((tubes, trees)) = vessels {
                    batch.set_mesh_tubes(&tubes, trees);
                }
                batch.set_look(theme_look());
                return Ok(batch);
            }
            Opened::Geometry(_) => return Err(BatchError::Data(GEOMETRY_REFUSED.to_owned())),
        };
        // the panels' variables by the store's images (none named: the first)
        let images: Vec<_> = store
            .images()
            .iter()
            .filter(|i| {
                !matches!(
                    i.kind,
                    voxstrata_data::ImageKind::Tags | voxstrata_data::ImageKind::Domain
                )
            })
            .cloned()
            .collect();
        if let Some(unknown) = doc
            .panels
            .iter()
            .find(|p| voxstrata_doc::resolve_var(&p.variable, &images).is_none())
        {
            return Err(BatchError::Document(format!(
                "panels.variable `{}`: the store has no such image",
                unknown.variable
            )));
        }
        let mut doc = doc.clone();
        doc.resolve_vars(&images);
        let doc = &doc;
        let mut sources = Vec::new();
        for panel in &doc.panels {
            if sources.iter().any(|(n, _)| *n == panel.variable) {
                continue;
            }
            let source = store.field(&panel.variable).await.map_err(|e| {
                BatchError::Document(format!("panels.variable `{}`: {e}", panel.variable))
            })?;
            sources.push((panel.variable.clone(), source));
        }
        let mut batch = Batch::with_sources(gpu, doc, Some(store), sources)?;
        let grid = batch.sources.values().next().map(|s| s.grid());
        if let Some(grid) = grid {
            batch.set_look(default_look(&grid));
        }
        Ok(batch)
    }

    /// The document's data from sources already open (Studio's): a source per variable its
    /// panels show, and the store they come from (none: no vessels or flow).
    pub fn with_sources(
        gpu: &Gpu,
        doc: &Document,
        store: Option<Arc<ResultStore>>,
        sources: Vec<(String, Arc<dyn BrickSource>)>,
    ) -> Result<Batch, BatchError> {
        let mut renderer = Renderer::new(gpu);
        let mut presenter = Presenter::new(doc, Sources::new());
        presenter.set_atlas_slots(renderer.atlas_slots());
        let limit = triangle_limit(&gpu.caps);
        presenter.set_triangle_limit(limit);
        presenter.set_volume_limits(VolumeLimits::of(&gpu.caps.limits));
        let mut ids = HashMap::new();
        let mut by_name = HashMap::new();
        for (i, (name, source)) in sources.into_iter().enumerate() {
            let id = i as VolumeId;
            // a grid beyond the device draws nothing: its panels say why
            let _ = renderer.add_volume(gpu, id, source.grid());
            presenter.insert_source(&name, source.clone(), id);
            ids.insert(name.clone(), id);
            by_name.insert(name, source);
        }
        // (a panel of no variable shows a geometry alone: [`Batch::set_geometry`])
        for panel in &doc.panels {
            if !panel.variable.is_empty() && !ids.contains_key(&panel.variable) {
                return Err(BatchError::Document(format!(
                    "panels.variable `{}`: not among the sources",
                    panel.variable
                )));
            }
        }
        // the vessels, as tubes of each volume (their values: the volume's lumen)
        if let Some(v) = store.as_ref().and_then(|s| s.vessels()) {
            let tubes = tubes_of(v);
            let mut not_drawn = 0;
            for &id in ids.values() {
                not_drawn = renderer.add_tubes(gpu, id, &tubes);
            }
            presenter.set_vessels(Some(VesselTrees {
                trees: v.trees.clone(),
                not_drawn,
                lumen: true,
            }));
        }
        Ok(Batch {
            gpu: gpu.clone(),
            doc: doc.clone(),
            store,
            renderer,
            presenter,
            iso: IsoBuilder::new(gpu.clone(), Arc::new(Kernels::new(gpu))),
            triangle_limit: limit,
            ids,
            sources: by_name,
            iso_meshes: Vec::new(),
            next_mesh: 0,
            lumen: HashMap::new(),
            flow_opened: false,
            levels: Vec::new(),
            mesh: None,
            mesh_kept: voxstrata_doc::present::MeshKept::new(),
            clears: Vec::new(),
            sampled: false,
            slide: None,
        })
    }

    /// The document's data from the mesh store `source` (Studio's exports, or one opened):
    /// the panels' variables are its images ([`mesh_images`]). Its pieces are made by `maker`
    /// (Studio's window's), else by a maker of its own.
    pub fn with_mesh(
        gpu: &Gpu,
        doc: &Document,
        source: Arc<dyn MeshSource>,
        maker: Option<Arc<MeshMaker>>,
    ) -> Result<Batch, BatchError> {
        let images = mesh_images(&source.variables());
        if let Some(unknown) = doc
            .panels
            .iter()
            .find(|p| voxstrata_doc::resolve_var(&p.variable, &images).is_none())
        {
            return Err(BatchError::Document(format!(
                "panels.variable `{}`: the store has no such variable",
                unknown.variable
            )));
        }
        let mut doc = doc.clone();
        doc.resolve_vars(&images);
        let renderer = Renderer::new(gpu);
        let mut presenter = Presenter::new(&doc, Sources::new());
        presenter.set_atlas_slots(renderer.atlas_slots());
        presenter.set_mesh(Some(source.clone()));
        let maker = maker
            .unwrap_or_else(|| Arc::new(MeshMaker::new(Arc::new(MeshInput::new(&source.mesh())))));
        let limit = triangle_limit(&gpu.caps);
        Ok(Batch {
            gpu: gpu.clone(),
            doc,
            store: None,
            renderer,
            presenter,
            iso: IsoBuilder::new(gpu.clone(), Arc::new(Kernels::new(gpu))),
            triangle_limit: limit,
            ids: HashMap::new(),
            sources: HashMap::new(),
            iso_meshes: Vec::new(),
            next_mesh: 0,
            lumen: HashMap::new(),
            flow_opened: true,
            levels: Vec::new(),
            mesh: Some((source, maker)),
            mesh_kept: voxstrata_doc::present::MeshKept::new(),
            clears: Vec::new(),
            sampled: false,
            slide: None,
        })
    }

    /// The vessel trees `trees` of the mesh store shown, their pieces `tubes` (a mesh store keeps
    /// no concentrations in their lumen: they are coloured by tree).
    pub fn set_mesh_tubes(&mut self, tubes: &[Tube], trees: Vec<String>) {
        let not_drawn =
            self.renderer
                .add_tubes(&self.gpu, voxstrata_doc::present::MESH_TUBES, tubes);
        self.presenter.set_vessels(Some(VesselTrees {
            trees,
            not_drawn,
            lumen: false,
        }));
    }

    /// Draw the geometry store of `pieces` over the data, or alone in the panels of no
    /// variable (Studio's exports: the pieces its window made).
    ///
    /// # Errors
    /// Where the device does not take its areas ([`BatchError::Data`], in the renderer's
    /// words).
    pub fn set_geometry(
        &mut self,
        pieces: &voxstrata_doc::present::GeometryPieces,
    ) -> Result<(), BatchError> {
        if !pieces.tubes.is_empty() {
            let not_drawn = self.renderer.add_tubes(
                &self.gpu,
                voxstrata_doc::present::GEOMETRY_TUBES,
                &pieces.tubes,
            );
            debug_assert!(
                pieces
                    .shown
                    .trees
                    .as_ref()
                    .is_none_or(|t| t.not_drawn == not_drawn)
            );
        }
        for (id, points) in &pieces.points {
            self.renderer.add_points(&self.gpu, *id, points);
        }
        let refused = |e: voxstrata_render::FemError| {
            BatchError::Data(format!("the geometry's areas are not drawn: {e}"))
        };
        for (id, geometry, cells) in &pieces.fems {
            self.renderer
                .add_fem(&self.gpu, *id, geometry)
                .map_err(refused)?;
            // no values: each area in its tag's colour
            let none = vec![f32::NAN; *cells];
            self.renderer
                .set_fem_values(&self.gpu, *id, voxstrata_render::FemValues::PerCell(&none))
                .map_err(refused)?;
        }
        self.presenter.set_geometry(Some(pieces.shown.clone()));
        Ok(())
    }

    /// Draw the slide `slide` under the data as `layer` says (its brightness and contrast; the
    /// document says whether it shows and how opaque it is): its tiles are read as the frames
    /// show them.
    pub fn set_slide(
        &mut self,
        slide: Arc<voxstrata_io::slide::Slide>,
        layer: voxstrata_render::SlideLayer,
    ) {
        self.renderer.add_slide(layer.slide, slide.pyramid());
        self.presenter.set_slide(Some(layer));
        self.slide = Some((layer.slide, slide));
    }

    /// Read the tiles of the slide the views of `scene` show and do not have yet; whether any
    /// were asked for.
    async fn update_slide(
        &mut self,
        scene: &voxstrata_render::RenderScene,
        tiles: &[Tile],
    ) -> Result<bool, BatchError> {
        let Some((id, slide)) = self.slide.clone() else {
            return Ok(false);
        };
        let mut wanted = Vec::new();
        for &(panel, [_, _, w, h]) in tiles {
            let view = Presenter::view_id(panel);
            for wish in self
                .renderer
                .slide_requests(scene, view, (w.max(1), h.max(1)))
            {
                if wish.0 == id && !wanted.contains(&wish.1) {
                    wanted.push(wish.1);
                }
            }
        }
        for key in &wanted {
            let tile = slide
                .tile(key.level, key.tile)
                .await
                .map_err(|e| BatchError::Data(format!("the slide {}: {e}", slide.name)))?;
            if !self.renderer.upload_slide_tile(&self.gpu, id, *key, &tile) {
                return Err(BatchError::Data(format!(
                    "the slide {}: a tile of level {} is not of its size",
                    slide.name, key.level
                )));
            }
        }
        Ok(!wanted.is_empty())
    }

    /// Start from the pieces of the mesh another presenter made (Studio's window's): what it
    /// made is not made again.
    pub fn seed_mesh(&mut self, pieces: voxstrata_doc::present::MeshPieces) {
        self.presenter.seed_mesh(pieces);
    }

    /// Draw with `look` (Studio's exports: the window's).
    pub fn set_look(&mut self, look: Look) {
        self.presenter.look = look;
    }

    /// Keep each panel's slice clear of `clears` (by panel), as a window does for its
    /// overlays: its frames show the slices where the window does.
    pub fn set_clears(&mut self, clears: Vec<Clearance>) {
        self.clears = clears;
    }

    /// The output times of the document's first panel's variable.
    pub fn times(&self) -> Vec<f64> {
        if let Some((source, _)) = &self.mesh {
            return source.times();
        }
        self.doc
            .panels
            .first()
            .and_then(|p| self.sources.get(&p.variable))
            .map(|s| s.time_values())
            .unwrap_or_default()
    }

    /// The levels the slices of the last frame were drawn from (0: the finest).
    pub fn slice_levels(&self) -> &[u8] {
        &self.levels
    }

    /// The document drawn.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// The document's picture at `size` pixels at output time `time` (none: the document's).
    pub async fn frame(
        &mut self,
        size: [u32; 2],
        time: Option<f64>,
    ) -> Result<image::RgbaImage, BatchError> {
        if size[0] == 0 || size[1] == 0 {
            return Err(BatchError::Document(format!(
                "size: {}x{} has no pixels",
                size[0], size[1]
            )));
        }
        if let Some(t) = time {
            self.doc.shared.time = Some(t);
        }
        let tiles = tiles(self.doc.panels.len(), size);
        let ports: Vec<ViewPort> = tiles
            .iter()
            .map(|&(panel, [_, _, w, h])| ViewPort {
                panel,
                size: [w.max(1), h.max(1)],
                scale: 1.0,
                clear: self.clears.get(panel).copied().unwrap_or(ViewPort::CLEAR),
            })
            .collect();
        self.sample().await?;
        let gpu = self.gpu.clone();
        for _ in 0..MAX_ROUNDS {
            let asked = self.update_flow().await?
                | self.update_iso().await?
                | self.update_lumen().await
                | self.update_mesh().await?;
            let (scene, requests, _) = self.presenter.frame(&self.doc, &ports);
            self.apply_mesh_updates()?;
            let mut missing = false;
            self.levels.clear();
            for &(panel, [_, _, w, h]) in &tiles {
                let view = Presenter::view_id(panel);
                let drawn = self
                    .renderer
                    .render_view(&gpu, &scene, view, (w.max(1), h.max(1)));
                missing |= drawn.missing;
                self.levels
                    .extend(drawn.levels.iter().map(|&(_, level)| level));
            }
            self.renderer.collect_feedback(&gpu, true);
            let mut wanted: Vec<(VolumeId, BrickKey)> =
                requests.iter().map(|r| (r.source, r.key)).collect();
            for &(panel, [_, _, w, h]) in &tiles {
                wanted.extend(self.renderer.volume_requests(
                    &gpu,
                    &scene,
                    Presenter::view_id(panel),
                    (w.max(1), h.max(1)),
                ));
            }
            let wanted = self.unread(wanted);
            let missing = missing | self.update_slide(&scene, &tiles).await?;
            if wanted.is_empty()
                && !missing
                && !asked
                && self.presenter.mesh_settled()
                && self.renderer.settled()
            {
                return self.capture(&scene, &tiles, size).await;
            }
            self.read(&wanted)?;
        }
        Err(BatchError::NotSettled(self.renderer.settle_report()))
    }

    /// Take the samples which say whether the images are drawn in log, and where a log range
    /// from 0 starts, once: of the images a panel draws in anything but linear.
    ///
    /// # Errors
    /// When one could not be read: without it the picture could be in another scale than
    /// Studio's. The next frame takes them again.
    async fn sample(&mut self) -> Result<(), BatchError> {
        if self.sampled {
            return Ok(());
        }
        for (name, source) in &self.sources {
            let used = self
                .doc
                .panels
                .iter()
                .any(|p| p.variable == *name && p.settings.log != Some(false));
            if source.resampled() || !used {
                continue;
            }
            let sample = voxstrata_pipeline::range::Sample::default()
                .read(source.as_ref())
                .await
                .map_err(|e| {
                    BatchError::Data(format!("the sample of `{name}` for its colour range: {e}"))
                })?;
            if let Some(sample) = sample {
                self.presenter.set_sample(name, sample);
            }
        }
        self.sampled = true;
        Ok(())
    }

    /// The bricks of `wanted` not resident, once each, of times written.
    fn unread(&self, mut wanted: Vec<(VolumeId, BrickKey)>) -> Vec<(VolumeId, BrickKey)> {
        wanted.sort_by(|a, b| b.1.level.cmp(&a.1.level).then(a.cmp(b)));
        wanted.dedup();
        let written: HashMap<VolumeId, u32> = self
            .ids
            .iter()
            .map(|(name, &id)| (id, self.sources[name].written()))
            .collect();
        wanted
            .into_iter()
            .filter(|(v, k)| {
                !self.renderer.is_resident(*v, *k) && written.get(v).is_some_and(|&w| k.time < w)
            })
            .collect()
    }

    /// Read `bricks` (in parallel) and upload them.
    fn read(&mut self, bricks: &[(VolumeId, BrickKey)]) -> Result<(), BatchError> {
        let by_id: HashMap<VolumeId, Arc<dyn BrickSource>> = self
            .ids
            .iter()
            .map(|(name, &id)| (id, self.sources[name].clone()))
            .collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let chunk = bricks.len().div_ceil(threads).max(1);
        let read: Vec<Result<Vec<Read>, BatchError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = bricks
                .chunks(chunk)
                .map(|part| {
                    let by_id = &by_id;
                    scope.spawn(move || {
                        part.iter()
                            .map(|&(v, k)| {
                                by_id[&v]
                                    .brick(k)
                                    // its guide made here, on the reading thread
                                    .map(|texels| (v, k, Brick::new(texels)))
                                    .map_err(|e| BatchError::Data(format!("brick {k:?}: {e}")))
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(BatchError::Data("a read panicked".into())))
                })
                .collect()
        });
        for part in read {
            for (v, k, brick) in part? {
                self.renderer.upload_brick(&self.gpu, v, k, &brick);
            }
        }
        Ok(())
    }

    /// Build the surfaces the panels want; whether any was built.
    async fn update_iso(&mut self) -> Result<bool, BatchError> {
        let wants = self.presenter.iso_wants(&self.doc);
        let mut built = false;
        for want in &wants {
            if self.iso_meshes.iter().any(|(w, _)| same_iso(w, want)) {
                continue;
            }
            let Some(source) = self.sources.get(&want.variable).cloned() else {
                continue;
            };
            let surface = self
                .iso
                .surface(
                    &source,
                    want.time,
                    want.lod,
                    want.value,
                    self.triangle_limit,
                )
                .await
                .map_err(|e| {
                    BatchError::Data(format!("the iso-surface of {}: {e}", want.variable))
                })?;
            let mesh = self.next_mesh;
            self.next_mesh += 1;
            self.renderer.add_mesh(&self.gpu, mesh, &surface.mesh);
            self.presenter.set_iso(
                want,
                IsoDrawn {
                    mesh,
                    triangles: surface.mesh.triangles() as u32,
                    complete: surface.complete,
                    span: surface.span,
                },
            );
            self.iso_meshes.push((want.clone(), mesh));
            built = true;
        }
        // the surfaces of other times go (a movie keeps no more than it shows)
        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.iso_meshes)
            .into_iter()
            .partition(|(w, _)| wants.iter().any(|want| same_iso(w, want)));
        for (want, mesh) in gone {
            self.renderer.remove_mesh(mesh);
            self.presenter.forget_iso(&want);
        }
        self.iso_meshes = keep;
        Ok(built)
    }

    /// Make what the mesh panels want; whether they wanted any. What cannot be made is an
    /// error: a picture without it would not be the document's.
    async fn update_mesh(&mut self) -> Result<bool, BatchError> {
        let Some((source, maker)) = &self.mesh else {
            return Ok(false);
        };
        let wants = self.presenter.take_mesh_wants();
        for want in &wants {
            let making =
                voxstrata_doc::present::make(maker, source.as_ref(), &self.mesh_kept, want);
            // a fault in making a piece is the document's error, not a hang or a crash
            let made = std::panic::AssertUnwindSafe(making)
                .catch_unwind()
                .await
                .unwrap_or_else(|panic| {
                    let why = panic
                        .downcast_ref::<&str>()
                        .map(|s| (*s).to_owned())
                        .or_else(|| panic.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "an unknown fault".to_owned());
                    Err(format!("A piece of the mesh could not be made: {why}"))
                });
            if let Err(why) = &made {
                return Err(BatchError::Data(why.clone()));
            }
            self.presenter.set_mesh_made(want, made);
        }
        Ok(!wants.is_empty())
    }

    /// Put on the renderer what the mesh panels drew this frame. A surface the GPU refuses is
    /// an error (what Studio's panel would say).
    fn apply_mesh_updates(&mut self) -> Result<(), BatchError> {
        let gpu = &self.gpu;
        for update in self.presenter.take_mesh_updates() {
            match update {
                MeshUpdate::AddFem { id, shape } => {
                    if let Err(e) = self.renderer.add_fem(gpu, id, &shape.geometry) {
                        return Err(BatchError::Gpu(fem_refusal(&e)));
                    }
                }
                MeshUpdate::FemValues {
                    id,
                    values,
                    per_cell,
                } => {
                    let values: &[f32] = &values;
                    let values = if per_cell {
                        voxstrata_render::FemValues::PerCell(values)
                    } else {
                        voxstrata_render::FemValues::Nodal(values)
                    };
                    if let Err(e) = self.renderer.set_fem_values(gpu, id, values) {
                        return Err(BatchError::Gpu(fem_refusal(&e)));
                    }
                }
                MeshUpdate::RemoveFem(id) => self.renderer.remove_fem(gpu, id),
                MeshUpdate::AddMesh { id, mesh } => self.renderer.add_mesh(gpu, id, &mesh),
                MeshUpdate::RemoveMesh(id) => self.renderer.remove_mesh(id),
            }
        }
        Ok(())
    }

    /// Give the presenter the flow it asks for; whether it asked for any.
    async fn update_flow(&mut self) -> Result<bool, BatchError> {
        let Some(store) = self.store.clone() else {
            return Ok(false);
        };
        let mut asked = false;
        if !self.flow_opened {
            self.flow_opened = true;
            self.presenter.set_flow(flow_images(&store).await);
            asked = true;
        }
        let images = self.presenter.flow_images().clone();
        for want in self.presenter.take_flow_wants() {
            let data = voxstrata_doc::present::read_flow(&images, &want)
                .await
                .map_err(|e| BatchError::Data(format!("the flow: {e}")))?;
            self.presenter.set_flow_data(&want, data);
            asked = true;
        }
        Ok(asked)
    }

    /// Give the tubes of the 3D panels that draw the trees their lumen values at the time
    /// shown; whether any were read.
    async fn update_lumen(&mut self) -> bool {
        let Some(vessels) = self.store.as_ref().and_then(|s| s.vessels()) else {
            return false;
        };
        let mut read = false;
        for panel in &self.doc.panels {
            if panel.settings.view != voxstrata_doc::ViewKind::ThreeD
                || panel.settings.vessel_style == voxstrata_doc::VesselStyle::Off
            {
                continue;
            }
            let (Some(&id), Some(source)) = (
                self.ids.get(&panel.variable),
                self.sources.get(&panel.variable),
            ) else {
                continue;
            };
            let time = Presenter::time_index(&self.doc, source.as_ref());
            if self.lumen.get(&id) == Some(&time) {
                continue;
            }
            // a variable without lumen values (a property) draws its trees' colours
            let values = vessels
                .lumen(&panel.variable, time)
                .await
                .unwrap_or_else(|_| vec![f32::NAN; vessels.radius.len()]);
            self.renderer.set_tube_values(&self.gpu, id, &values);
            self.lumen.insert(id, time);
            read = true;
        }
        read
    }

    /// Read the panels' pictures back into one picture.
    async fn capture(
        &mut self,
        scene: &RenderScene,
        tiles: &[Tile],
        size: [u32; 2],
    ) -> Result<image::RgbaImage, BatchError> {
        let mut out = image::RgbaImage::new(size[0], size[1]);
        for &(panel, [x, y, w, h]) in tiles {
            if w == 0 || h == 0 {
                continue;
            }
            let picture = self
                .renderer
                .capture(&self.gpu, scene, Presenter::view_id(panel), (w, h))
                .await;
            image::imageops::replace(&mut out, &picture, i64::from(x), i64::from(y));
        }
        Ok(out)
    }
}

/// The document's picture at `size` pixels at output time `time` (none: the document's), with
/// every brick it needs read: [`Batch::open`], then [`Batch::frame`].
pub async fn render(
    gpu: &Gpu,
    doc: &Document,
    size: [u32; 2],
    time: Option<f64>,
) -> Result<image::RgbaImage, BatchError> {
    Batch::open(gpu, doc).await?.frame(size, time).await
}

/// A GPU by `adapter` (an index among the adapters, or a part of a name; none: the default, or
/// `WGPU_ADAPTER_NAME`).
pub async fn gpu(adapter: Option<&str>) -> Result<Gpu, BatchError> {
    let Some(want) = adapter else {
        return Gpu::headless()
            .await
            .map_err(|e| BatchError::Gpu(e.to_string()));
    };
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapters = instance.enumerate_adapters(wgpu::Backends::all()).await;
    let chosen = match want.parse::<usize>() {
        Ok(i) => adapters.into_iter().nth(i),
        Err(_) => {
            let want = want.to_lowercase();
            adapters
                .into_iter()
                .find(|a| a.get_info().name.to_lowercase().contains(&want))
        }
    };
    let adapter = chosen.ok_or_else(|| BatchError::Gpu(format!("no adapter {want}")))?;
    Gpu::open(&adapter)
        .await
        .map_err(|e| BatchError::Gpu(e.to_string()))
}

/// The names of the GPUs, by index (`--adapter`).
pub async fn adapters() -> Vec<String> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    instance
        .enumerate_adapters(wgpu::Backends::all())
        .await
        .iter()
        .map(|a| {
            let i = a.get_info();
            format!("{} ({:?})", i.name, i.backend)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::tiles;

    #[test]
    fn the_tiles_cover_the_picture() {
        assert_eq!(tiles(1, [100, 50]), vec![(0, [0, 0, 100, 50])]);
        assert_eq!(
            tiles(3, [100, 50]),
            vec![
                (0, [0, 0, 50, 25]),
                (1, [50, 0, 50, 25]),
                (2, [0, 25, 100, 25])
            ]
        );
    }
}
