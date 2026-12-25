//! The messages between the window and its render worker: each one comes back as it was sent.

use glam::Vec3;
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use voxstrata_render::{
    BoxLayer, Camera, Hit, Layer, LayerKind, RenderScene, Scale, TriMesh, Tube, View, VolumeLayer,
    VolumeMode,
};
use voxstrata_studio::bridge::{
    FrameTime, FromWorker, SlideRefusal, SourceDesc, SourceSpec, Status, ToWorker, ViewFrame, Wish,
    WorkerFrame, decode, encode,
};

fn key(time: u32) -> BrickKey {
    BrickKey {
        time,
        level: 1,
        brick: [2, 0, 3],
    }
}

fn scene() -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 3,
            camera: Camera::orbit(Vec3::new(1.0, 2.0, 3.0), 40.0, 0.3, 0.5),
            background: [0.1, 0.1, 0.12, 1.0],
            layers: vec![9, 7, 8],
            volume_scale: 0.5,
        }],
        layers: vec![
            Layer {
                id: 7,
                visible: true,
                kind: LayerKind::Volume(VolumeLayer {
                    min_level: 0,
                    volume: 1,
                    time: 4,
                    scale: Scale::Linear { lo: 0.0, hi: 2.5 },
                    colormap: voxstrata_render::Colormap::Viridis,
                    density: 0.06,
                    opacity: [0.04, 0.9],
                    mode: VolumeMode::Composite,
                    step: 0.5,
                    clip: None,
                }),
            },
            Layer {
                id: 8,
                visible: false,
                kind: LayerKind::Box(BoxLayer {
                    min: Vec3::ZERO,
                    max: Vec3::splat(64.0),
                    color: [0.3, 0.3, 0.3, 1.0],
                    fill: Default::default(),
                }),
            },
            Layer {
                id: 9,
                visible: true,
                kind: LayerKind::Slide(voxstrata_render::SlideLayer {
                    slide: 1,
                    brightness: -0.1,
                    contrast: 1.3,
                    opacity: 0.8,
                }),
            },
        ],
    }
}

fn grid() -> VolumeGrid {
    VolumeGrid {
        dims: [64, 48, 32],
        levels: 3,
        voxel_size: 5.0,
        origin: Vec3::new(-1.0, 0.0, 2.0),
        value_offset: 0.25,
        value_scale: 1000.0,
    }
}

fn round_trip_to(message: ToWorker) {
    let bytes = encode(&message);
    assert_eq!(decode::<ToWorker>(&bytes).expect("it decodes"), message);
}

fn round_trip_from(message: FromWorker) {
    let bytes = encode(&message);
    assert_eq!(decode::<FromWorker>(&bytes).expect("it decodes"), message);
}

#[test]
fn messages_round_trip() {
    let source = SourceDesc {
        spec: SourceSpec::Store {
            url: "http://127.0.0.1:8787/g/0123456789ab/stores/runs/a/result.zarr".into(),
            token: voxstrata_studio::Credential::new("http://127.0.0.1:8787/", "secret"),
            field: "glucose".into(),
        },
        grid: grid(),
        times: 8,
        written: 5,
        value_range: [0.0, 4.5],
    };
    for message in [
        ToWorker::Reset,
        ToWorker::Volume {
            id: 1,
            grid: grid(),
            source: source.clone(),
        },
        ToWorker::Volume {
            id: 2,
            grid: grid(),
            source: SourceDesc {
                spec: SourceSpec::Synthetic {
                    edge: 128,
                    levels: 2,
                    times: 6,
                },
                ..source.clone()
            },
        },
        ToWorker::RemoveVolume { id: 2 },
        ToWorker::Mesh {
            id: 9,
            mesh: TriMesh {
                positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: vec![[0.0, 0.0, 1.0]; 3],
                indices: vec![0, 1, 2],
            },
        },
        ToWorker::RemoveMesh { id: 9 },
        ToWorker::Tubes {
            id: 1,
            tubes: vec![Tube {
                a: Vec3::ZERO,
                b: Vec3::X,
                radius: 2.0,
                tree: 1,
                value: 0.5,
            }],
        },
        ToWorker::TubeValues {
            id: 1,
            values: vec![1.0, 2.0],
        },
        ToWorker::RemoveTubes { id: 1 },
        ToWorker::Points {
            id: 1 << 42,
            points: vec![voxstrata_render::Point {
                at: Vec3::new(1.0, 2.0, 3.0),
                label: 2,
                value: 0.25,
            }],
        },
        ToWorker::RemovePoints { id: 1 << 42 },
        ToWorker::Volume {
            id: 3,
            grid: grid(),
            source: SourceDesc {
                spec: SourceSpec::Raster {
                    url: "http://127.0.0.1:8787/geometry.zarr".into(),
                    token: None,
                    raster: "cyp2e1".into(),
                },
                ..source.clone()
            },
        },
        ToWorker::ForgetTime { id: 1, time: 4 },
        ToWorker::RetryFailed,
        ToWorker::Slide {
            id: 1,
            generation: 3,
            pyramid: voxstrata_render::SlidePyramid {
                levels: vec![voxstrata_render::SlideLevel {
                    size: [26040, 41945],
                    tile: [1024, 1024],
                    um_per_px: 0.221_067_757_267_602_5,
                    origin_um: [0.0, 0.0],
                }],
            },
            spec: voxstrata_studio::bridge::SlideSpec {
                url: "http://127.0.0.1:8787/slide.ome.zarr".into(),
                token: voxstrata_studio::Credential::new("http://127.0.0.1:8787/", "t0ken"),
            },
        },
        ToWorker::RemoveSlide { id: 1 },
        ToWorker::RetrySlides,
        ToWorker::KeepViews { views: vec![1, 3] },
        ToWorker::Frame(WorkerFrame {
            seq: 42,
            views: vec![ViewFrame {
                key: 0,
                view: 3,
                size: [960, 600],
                scene: scene(),
            }],
            wishes: vec![
                Wish {
                    volume: 1,
                    key: key(4),
                    prefetch: None,
                },
                Wish {
                    volume: 1,
                    key: key(5),
                    prefetch: Some(0),
                },
            ],
            written: vec![(1, 5)],
            three_d: vec![0],
        }),
        ToWorker::Pick {
            id: 5,
            view: 3,
            pixel: [400, 300],
            among: Some(vec![7]),
        },
    ] {
        round_trip_to(message);
    }
    for message in [
        FromWorker::Ready {
            adapter: "Intel UHD 770 · WebGPU".into(),
            atlas_slots: 512,
        },
        FromWorker::Failed {
            why: "no adapter".into(),
        },
        FromWorker::Status(Status {
            coarser: vec![(3, 1)],
            frame: 42,
            settled: false,
            pending: 3,
            failed: vec![(
                1,
                key(2),
                voxstrata_studio::bridge::DataError::Store {
                    what: "brick".into(),
                    message: "HTTP 404".into(),
                },
            )],
            atlas_used: 12,
            atlas_slots: 512,
            fem_bytes: 1 << 20,
            uploads: 99,
            next_due_ms: Some(500),
            report: "generation 3 drawn 2".into(),
            resident: Some(vec![(1, vec![key(0), key(1)])]),
            tiles_pending: 4,
            tiles_failed: vec![(
                1,
                voxstrata_render::TileKey {
                    level: 3,
                    tile: [2, 5],
                },
                voxstrata_studio::bridge::DataError::Failed("no answer".into()),
            )],
            tiles_resident: 7,
        }),
        FromWorker::Picked {
            id: 5,
            hit: Some(Hit {
                layer: 7,
                position: Vec3::new(10.0, 20.0, 5.0),
                item: 0,
                error: 0.25,
            }),
        },
        FromWorker::Picked { id: 6, hit: None },
        FromWorker::Frames(vec![
            FrameTime {
                cpu_ms: 1.5,
                interval_ms: Some(16.7),
            },
            FrameTime {
                cpu_ms: 0.4,
                interval_ms: None,
            },
        ]),
        FromWorker::SlideRefused {
            id: 1,
            generation: 2,
            why: SlideRefusal::TooLarge {
                tile: [512, 70000],
                most: 16382,
            },
        },
        FromWorker::SlideRefused {
            id: 1,
            generation: 3,
            why: SlideRefusal::Unopened("no OME-Zarr image there".into()),
        },
    ] {
        round_trip_from(message);
    }
}

#[test]
fn a_message_cut_short_is_refused() {
    let bytes = encode(&ToWorker::Frame(WorkerFrame {
        seq: 1,
        views: vec![ViewFrame {
            key: 0,
            view: 3,
            size: [10, 10],
            scene: scene(),
        }],
        wishes: Vec::new(),
        written: Vec::new(),
        three_d: Vec::new(),
    }));
    assert!(decode::<ToWorker>(&bytes[..bytes.len() / 2]).is_err());
}

#[test]
fn a_brick_guide_is_said_beside_its_texels_and_an_answer_without_one_is_refused() {
    use voxstrata_render::volume::BrickGuide;
    use voxstrata_studio::bridge::{GuideSaid, guide_heard, guide_said};
    for guide in [
        BrickGuide::Full,
        BrickGuide::Empty,
        BrickGuide::Words(vec![1, 2, 3]),
    ] {
        let said = guide_said(&guide);
        let heard = match said {
            GuideSaid::Tag(tag) => guide_heard(Some(tag), None),
            GuideSaid::Words(words) => guide_heard(None, Some(words.to_vec())),
        };
        assert_eq!(heard, Ok(guide));
    }
    // a decode worker that answers texels without a guide, or with one not known: an error,
    // not a guess
    let missing = guide_heard(None, None).unwrap_err();
    assert!(missing.contains("without the guide"), "{missing}");
    let unknown = guide_heard(Some("partial"), None).unwrap_err();
    assert!(unknown.contains("partial"), "{unknown}");
}
