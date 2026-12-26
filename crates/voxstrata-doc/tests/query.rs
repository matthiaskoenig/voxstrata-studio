//! Studio's URL grammar (`docs/url.md`): the whole view in the query, a panel's settings under
//! its number, defaults left out, what is not known said and left out, and every document the
//! grammar holds read back as it was written.

use voxstrata_doc::query::{Given, MAX_PANELS, NAMES, PANEL_NAMES, pairs_of};
use voxstrata_doc::{
    Axis, CameraState, Colormap, Document, Iso, MAX_PINS, Mode3d, Panel, PanelSettings, Projection,
    RangeMode, Side, Source, Theme, VectorOverlay, VesselColour, VesselStyle, View2d, ViewKind,
    VolumeSettings, nearest_time,
};

fn notes_of(query: &str) -> (Document, Vec<String>) {
    let (d, notes) = Document::from_query(query);
    (d, notes.into_iter().map(|n| n.text).collect())
}

/// A document of most settings away from their defaults.
fn document() -> Document {
    let mut d = Document::new(Some(Source::Store {
        url: "http://127.0.0.1:8787/stores/bile-200um/result.zarr".into(),
        server: None,
    }));
    d.geometry = Some("http://127.0.0.1:8787/g/geometry.zarr".into());
    d.slide = Some("http://127.0.0.1:8787/s/slide.ome.zarr".into());
    d.panels = vec![
        Panel {
            variable: "ged".into(),
            settings: PanelSettings {
                view: ViewKind::ThreeD,
                mode: Mode3d::Iso,
                iso: [Iso::At(1.5), Iso::Off, Iso::Auto],
                colormap: Colormap::Magma,
                log: Some(true),
                tags: Some(vec!["wall".into(), "outer".into()]),
                vectors: VectorOverlay::Flux("ged".into()),
                pressure_lines: true,
                vessel_style: VesselStyle::Lines,
                ..PanelSettings::default()
            },
        },
        Panel {
            variable: "cells.ged".into(),
            settings: PanelSettings {
                range: RangeMode::Fixed { lo: 0.5, hi: 2.0 },
                edges: Some(false),
                tags: Some(Vec::new()),
                vessel_colour: VesselColour::Tree,
                arrows: true,
                arrows_opacity: 0.4,
                flow_lines: true,
                ..PanelSettings::default()
            },
        },
    ];
    let s = &mut d.shared;
    s.time = Some(960.0);
    s.camera = Some(CameraState {
        target: [100.0, 0.0, 150.5],
        yaw: -150.0,
        pitch: 30.0,
        distance: 1300.0,
    });
    s.slice.axis = Axis::X;
    s.slice.position_um = [Some(-20.5), None, None];
    s.pins = vec![vec![30120.5, 20200.0, 10.0], vec![30400.0, 20300.2, 0.0]];
    s.clip = false;
    s.side = Side::High;
    s.volume = VolumeSettings {
        opacity: Some([0.125, 0.8]),
        density: Some(0.0123),
        projection: Projection::Maximum,
        step: Some(0.25),
        full_moving: true,
    };
    s.vessel_opacity = 0.5;
    s.trees = Some(vec!["A".into(), "V".into()]);
    s.whole_trees = true;
    s.budget_mib = Some(512);
    s.autoplay = true;
    s.theme = Some(Theme::Light);
    d
}

#[test]
fn the_query_reads_cleanly() {
    let d = document();
    assert_eq!(
        d.to_query(),
        "store=http://127.0.0.1:8787/stores/bile-200um/result.zarr\
         &geometry=http://127.0.0.1:8787/g/geometry.zarr\
         &slide=http://127.0.0.1:8787/s/slide.ome.zarr\
         &p1.var=ged&p1.view=3d&p1.mode=iso&p1.map=magma&p1.scale=log&p1.iso=1.5,off,\
         &p1.tags=wall,outer&p1.vectors=flux:ged&p1.lines.pressure=1&p1.vessels=lines\
         &p2.var=cells.ged&p2.range=0.5,2&p2.edges=0&p2.tags=none&p2.lines.flow=1\
         &p2.arrows=1&p2.arrows.opacity=0.4&p2.vessels.colour=tree\
         &time=960&pins=30120.5,20200,10;30400,20300.2,0&slice=x:-20.5\
         &cam=100,0,150.5,-150,30,1300&clip=0&side=above\
         &volume.opacity=0.125,0.8&volume.density=0.0123&volume.projection=maximum\
         &volume.step=0.25&volume.moving=full\
         &vessels.trees=A,V&vessels.opacity=0.5&vessels.whole=1\
         &autoplay=1&theme=light&budget=512"
    );
    let (back, notes) = Document::from_query(&d.to_query());
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(back, d);
}

#[test]
fn defaults_are_left_out() {
    assert_eq!(Document::new(None).to_query(), "");
    let store = Document::new(Some(Source::Store {
        url: "/data/run/result.zarr".into(),
        server: None,
    }));
    assert_eq!(store.to_query(), "store=/data/run/result.zarr");
    let server = Document::new(Some(Source::Server {
        url: "http://127.0.0.1:8787/".into(),
    }));
    assert_eq!(server.to_query(), "server=http://127.0.0.1:8787/");
    // one panel of the store's first variable is the default: two panels name both
    let mut two = Document::new(None);
    two.panels.push(Panel {
        variable: String::new(),
        settings: PanelSettings::default(),
    });
    assert_eq!(two.to_query(), "p1.var=&p2.var=");
    assert_eq!(Document::from_query(&two.to_query()).0, two);
    // the browser run's scene and workers
    let mut run = Document::new(None);
    run.run.scene = Some("lobule2d".into());
    run.run.workers = Some(4);
    assert_eq!(run.to_query(), "scene=lobule2d&workers=4");
}

#[test]
fn workers_are_0_to_256() {
    for n in [0, 1, 255, 256] {
        let (d, notes) = notes_of(&format!("scene=lobule2d&workers={n}"));
        assert!(notes.is_empty(), "{n}: {notes:?}");
        assert_eq!(d.run.workers, Some(n));
        assert_eq!(Document::from_query(&d.to_query()).0, d);
    }
    for bad in ["257", "-1", "1.5", "many"] {
        let (d, notes) = notes_of(&format!("scene=lobule2d&workers={bad}"));
        assert_eq!(d.run.workers, None, "{bad}");
        assert!(
            notes.iter().any(|n| n.contains("from 0 to 256")),
            "{bad}: {notes:?}"
        );
    }
}

#[test]
fn panels_are_addressed_by_their_number() {
    let (d, notes) = notes_of("p2.var=P&p1.var=S&p1.view=3d&p2.mode=volume");
    assert!(notes.is_empty(), "{notes:?}");
    let vars: Vec<&str> = d.panels.iter().map(|p| p.variable.as_str()).collect();
    assert_eq!(vars, ["S", "P"]);
    assert_eq!(d.panels[0].settings.view, ViewKind::ThreeD);
    assert_eq!(d.panels[1].settings.view, ViewKind::TwoD);
    assert_eq!(d.panels[1].settings.mode, Mode3d::Volume);
    // a number left out closes up: panels 1 and 3 are the first two
    let (d, notes) = notes_of("p1.var=S&p3.var=P");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(d.panels.len(), 2);
    assert_eq!(d.to_query(), "p1.var=S&p2.var=P");
    // a panel of no variable named shows the store's first
    let (d, _) = notes_of("p1.map=grey");
    assert_eq!(d.panels.len(), 1);
    assert_eq!(d.panels[0].variable, "");
    assert_eq!(d.panels[0].settings.colormap, Colormap::Grey);
    // more panels than Studio lays out are said
    let (d, notes) = notes_of(&format!("p1.var=S&p{}.var=P", MAX_PANELS + 1));
    assert_eq!(d.panels.len(), 1);
    assert_eq!(
        notes,
        [format!(
            "The link's panel {} is past the {MAX_PANELS} panels Studio shows, so it is left \
             out.",
            MAX_PANELS + 1
        )]
    );
}

#[test]
fn values_not_known_are_said_and_shown_as_the_default() {
    let (d, notes) = notes_of(
        "p1.mode=wavy&p1.iso=1,x,3&p1.map=rainbow&budget=abc&clip=maybe&cam=1,2&p1.range=7",
    );
    assert_eq!(d.panels[0].settings.mode, Mode3d::Cutaway);
    assert_eq!(
        d.panels[0].settings.iso,
        [Iso::At(1.0), Iso::Auto, Iso::At(3.0)]
    );
    assert_eq!(d.panels[0].settings.colormap, Colormap::Viridis);
    assert_eq!(d.panels[0].settings.range, RangeMode::AllTimes);
    assert_eq!(d.shared.budget_mib, None);
    assert!(d.shared.clip);
    assert_eq!(d.shared.camera, None);
    assert_eq!(
        notes,
        [
            "The link's p1.mode=wavy is not cutaway, iso or volume, so the cutaway is shown.",
            "The link's p1.iso=1,x,3 holds x, which is not a number, off or empty, so that \
             level is the default.",
            "The link's p1.map=rainbow is not viridis, cividis, magma, diverging or grey, so \
             viridis is shown.",
            "The link's budget=abc is not a whole number of MiB above 0, so the device's own budget is used.",
            "The link's clip=maybe is not 1 or 0, so the clip is on.",
            "The link's cam=1,2 is not six numbers tx,ty,tz,yaw,pitch,distance with the \
             distance above 0, so the camera is fitted to the store.",
            "The link's p1.range=7 is not all, time or two numbers lo,hi, so the range of all \
             times is shown.",
        ]
    );
    // what is not known is left out of the query written again
    assert_eq!(d.to_query(), "p1.iso=1,,3");
}

/// The edges, the tags, the flow lines and the vessels' style and colour are each panel's own in
/// the address, and a value not known of each is said, the panel shown by the default.
#[test]
fn edges_tags_flow_lines_and_vessels_are_each_panels_own() {
    let query = "p1.var=S&p1.edges=1&p1.tags=portal,central&p1.lines.flow=1&p1.vessels=lines\
                 &p1.vessels.colour=tree&p2.var=P&p2.edges=0&p2.tags=none&p2.vessels=off";
    let (d, notes) = notes_of(query);
    assert_eq!(notes, Vec::<String>::new());
    let of = |k: usize| {
        let s = &d.panels[k].settings;
        (
            s.edges,
            s.tags.clone(),
            s.flow_lines,
            s.vessel_style,
            s.vessel_colour,
        )
    };
    let default = PanelSettings::default();
    assert_eq!(
        of(0),
        (
            Some(true),
            Some(vec!["portal".to_owned(), "central".to_owned()]),
            true,
            VesselStyle::Lines,
            VesselColour::Tree
        )
    );
    assert_eq!(
        of(1),
        (
            Some(false),
            Some(Vec::new()),
            default.flow_lines,
            VesselStyle::Off,
            default.vessel_colour
        )
    );
    assert_eq!(notes_of(&d.to_query()).0, d, "and written again");
    let (d, notes) = notes_of(
        "p1.var=S&p2.var=P&p2.edges=thick&p2.lines.flow=many&p2.vessels=pipes&p2.vessels.colour=red",
    );
    assert_eq!(d.panels[1].settings, default);
    assert_eq!(
        notes,
        [
            "The link's p2.edges=thick is not 1 or 0, so the store's own edges are shown.",
            "The link's p2.lines.flow=many is not 1 or 0, so the flow lines are off.",
            "The link's p2.vessels=pipes is not tubes, lines or off, so the vessels are drawn as \
             tubes.",
            "The link's p2.vessels.colour=red is not lumen or tree, so the lumen colours the \
             vessels.",
        ]
    );
}

#[test]
fn names_not_known_are_said_and_left_out() {
    let (d, notes) = notes_of("store=/a/result.zarr&zoom=2&p1.colour=red&vars=S");
    assert_eq!(d.to_query(), "store=/a/result.zarr");
    assert_eq!(
        notes,
        [
            "The link's zoom is not a setting Studio knows, so it is left out.",
            "The link's p1.colour is not a setting Studio knows, so it is left out.",
            "The link's vars is not a setting Studio knows, so it is left out.",
        ]
    );
    // every name the grammar knows reads a value of its type without a note
    for name in NAMES {
        let value = match *name {
            "store" | "server" | "geometry" | "slide" | "builder" => "http://h/a.zarr",
            "scene" => "lobule",
            "workers" | "budget" => "4",
            "time" | "speed" => "2.5",
            "pins" => "1,2,3;4,5",
            "slice" => "y:4,x:2",
            "frame" => "1,2,0.5",
            "cam" => "1,2,3,30,20,400",
            "side" => "above",
            "volume.opacity" => "0.1,0.5",
            "volume.projection" => "maximum",
            "volume.moving" => "full",
            "vessels.trees" => "A,V",
            "theme" => "light",
            // the switches on by default
            "loop" | "clip" | "geometry.shown" | "slide.shown" | "data.shown" | "bounds.shown" => {
                "0"
            }
            "geometry.areas" => "outlined",
            "slide.data" => "0.5",
            "totals" => "glucose.balance,,glucose.amount.cells",
            n if n.ends_with("opacity") => "0.5",
            _ => "1",
        };
        let (_, notes) = notes_of(&format!("{name}={value}"));
        assert!(notes.is_empty(), "{name}={value}: {notes:?}");
        // and nothing else of it is left out: it is written back
        let (d, _) = notes_of(&format!("{name}={value}"));
        assert!(
            d.to_query()
                .split('&')
                .any(|p| p.starts_with(&format!("{name}="))),
            "{name}={value}: {}",
            d.to_query()
        );
    }
    for name in PANEL_NAMES {
        let (_, notes) = notes_of(&format!("p1.{name}="));
        assert!(notes.is_empty(), "p1.{name}: {notes:?}");
    }
}

#[test]
fn a_token_in_the_query_is_said_and_never_written() {
    let (d, notes) = notes_of("store=http://h/s/result.zarr&token=secret");
    assert_eq!(d.to_query(), "store=http://h/s/result.zarr");
    assert_eq!(
        notes,
        [
            "The link holds a token in its query, where every server it goes to sees it, so it is \
          left out. Give the token after # instead: #token=..."
        ]
    );
    assert!(!d.to_query().contains("secret"));
}

#[test]
fn addresses_are_escaped_and_read_back() {
    let mut d = Document::new(Some(Source::Store {
        url: "http://h/a b/x&y#z/result.zarr?v=1+2".into(),
        server: None,
    }));
    d.panels[0].variable = "S+T".into();
    let q = d.to_query();
    assert_eq!(
        q,
        "store=http://h/a%20b/x%26y%23z/result.zarr?v%3D1%2B2&p1.var=S%2BT"
    );
    assert_eq!(Document::from_query(&q).0, d);
    // a query with its "?" and a value with "+" for a space, as a browser writes a form's
    assert_eq!(
        Document::from_query("?p1.var=a+b").0.panels[0].variable,
        "a b"
    );
}

/// A bare `builder` names no study: the page of a study that no link names has it in its address,
/// so that it is isolated when it is loaded again. It is read as nothing, and said nothing of.
#[test]
fn a_builder_without_an_address_names_no_study() {
    for query in ["builder", "builder=", "builder&theme=light"] {
        let (d, notes) = notes_of(query);
        assert_eq!(d.builder, None, "{query}");
        assert_eq!(notes, [""; 0], "{query}");
    }
}

#[test]
fn builder_is_read_and_written_in_the_link() {
    let (d, notes) = notes_of("builder=https://h/studies/liver/study.json");
    assert!(notes.is_empty(), "{notes:?}");
    let address = "https://h/studies/liver/study.json";
    assert_eq!(d.builder.as_deref(), Some(address));
    assert_eq!(d.source, None);
    assert_eq!(d.to_query(), format!("builder={address}"));

    // beside a store, after it
    let (d, notes) = notes_of("builder=/home/a/study.json&store=http://h/result.zarr");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(
        d.to_query(),
        "store=http://h/result.zarr&builder=/home/a/study.json"
    );

    // escaped as a store's address is
    let path = "/home/a b/x&y#z/study.json?v=1+2";
    let d = Document {
        builder: Some(path.into()),
        ..Document::new(None)
    };
    let query = d.to_query();
    assert_eq!(query, "builder=/home/a%20b/x%26y%23z/study.json?v%3D1%2B2");
    assert_eq!(notes_of(&query), (d, Vec::new()));

    // none and an empty one are the same, and a document written before the name was reads
    assert_eq!(notes_of("builder=").0.builder, None);
    let mut value = serde_json::to_value(Document::new(None)).unwrap();
    value.as_object_mut().unwrap().remove("builder");
    let old: Document = serde_json::from_value(value).unwrap();
    assert_eq!(old, Document::new(None));
}

#[test]
fn the_pairs_of_an_element_read_as_the_query_does() {
    let d = document();
    let pairs: Vec<(String, String)> = d
        .to_query()
        .split('&')
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap();
            (k.to_owned(), v.replace("%20", " "))
        })
        .collect();
    let (back, notes) = Document::from_pairs(pairs);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(back, d);
}

#[test]
fn the_notes_of_an_elements_attributes_name_the_element() {
    let nine: Vec<String> = (0..9).map(|i| format!("{i},1,2")).collect();
    let nine = nine.join(";");
    let pairs = [
        ("p1.mode", "wavy"),
        ("p1.iso", "1,x,3,4"),
        ("zoom", "2"),
        ("p1.colour", "red"),
        ("pins", "1,2;6"),
        ("token", "secret"),
        ("p17.var", "x"),
        ("clip", "maybe"),
    ];
    let (d, notes) = Document::from_pairs_given(&Document::new(None), pairs, Given::Element);
    let notes: Vec<String> = notes.into_iter().map(|n| n.text).collect();
    assert_eq!(
        notes,
        [
            "The element's p1.mode=wavy is not cutaway, iso or volume, so the cutaway is shown.",
            "The element's p1.iso=1,x,3,4 holds x, which is not a number, off or empty, so that \
             level is the default.",
            "The element's p1.iso=1,x,3,4 holds 4 levels and a panel has 3, so the others are \
             left out.",
            "The element's zoom is not a setting Studio knows, so it is left out.",
            "The element's p1.colour is not a setting Studio knows, so it is left out.",
            "The element's point 6 is not x,y or x,y,z in um, so it is left out.",
            "The element holds a token in an attribute, where anyone who reads the page sees it, \
             so it is left out. Set the element's token property instead.",
            "The element's panel 17 is past the 16 panels Studio shows, so it is left out.",
            "The element's clip=maybe is not 1 or 0, so the clip is on.",
        ]
    );
    assert!(!d.to_query().contains("secret"));
    let (_, notes) = Document::from_pairs_given(
        &Document::new(None),
        [("pins", nine.as_str())],
        Given::Element,
    );
    assert_eq!(
        notes.into_iter().map(|n| n.text).collect::<Vec<_>>(),
        ["The element pins 9 points and Studio pins at most 8, so the last 1 is left out."]
    );
    // a link's notes are the link's, as before
    let (_, notes) = Document::from_pairs_given(&Document::new(None), pairs, Given::Link);
    assert!(
        notes.iter().all(|n| n.text.starts_with("The link")),
        "{notes:?}"
    );
}

#[test]
fn more_than_eight_pins_are_dropped_with_a_note() {
    let pins: Vec<String> = (0..9).map(|i| format!("{i},1,2")).collect();
    let (d, notes) = notes_of(&format!("pins={}", pins.join(";")));
    assert_eq!(d.shared.pins.len(), MAX_PINS);
    assert_eq!(d.shared.pins[7], [7.0, 1.0, 2.0]);
    assert_eq!(
        notes,
        ["The link pins 9 points and Studio pins at most 8, so the last 1 is left out."]
    );
    // points of 2 and 3 coordinates are kept: the window drops those of the other dimension
    // than its store's
    let (d, notes) = notes_of("pins=1,2;3,4,5;6");
    assert_eq!(d.shared.pins, vec![vec![1.0, 2.0], vec![3.0, 4.0, 5.0]]);
    assert_eq!(
        notes,
        ["The link's point 6 is not x,y or x,y,z in um, so it is left out."]
    );
}

#[test]
fn the_time_of_a_link_is_the_nearest_output_time() {
    let times = [0.0, 10.0, 20.0, 40.0];
    assert_eq!(nearest_time(&times, 12.0), Some(1));
    assert_eq!(nearest_time(&times, 17.0), Some(2));
    // the earlier of two as near
    assert_eq!(nearest_time(&times, 15.0), Some(1));
    assert_eq!(nearest_time(&times, 30.0), Some(2));
    // outside: the first or the last
    assert_eq!(nearest_time(&times, -5.0), Some(0));
    assert_eq!(nearest_time(&times, 1e9), Some(3));
    assert_eq!(nearest_time(&[], 3.0), None);
}

/// A random number generator's document: every setting the grammar holds, in the steps it
/// writes them (positions and the camera to 0.1 um, opacities to 0.01, the 2D framing's zoom to
/// four digits).
fn random_document(rng: &mut fastrand::Rng) -> Document {
    let word = |rng: &mut fastrand::Rng| -> String {
        let chars = "abcxyzABC019._-:/ &#%+=?é;,";
        (0..rng.usize(1..8))
            .map(|_| {
                chars
                    .chars()
                    .nth(rng.usize(..chars.chars().count()))
                    .unwrap()
            })
            .collect()
    };
    // names in lists hold neither the list's separator nor the word of an empty list
    let name = |rng: &mut fastrand::Rng| -> String {
        let chars = "abcxyzABC019._-";
        (0..rng.usize(1..6))
            .map(|_| chars.chars().nth(rng.usize(..chars.len())).unwrap())
            .collect::<String>()
            .replace("none", "nane")
    };
    let tenth = |rng: &mut fastrand::Rng| f64::from(rng.i32(-200_000..200_000)) / 10.0;
    let share = |rng: &mut fastrand::Rng| rng.u32(0..=100) as f32 / 100.0;
    let number = |rng: &mut fastrand::Rng| -> f64 {
        format!("{}e{}", rng.i64(-99_999..99_999), rng.i32(-8..8))
            .parse()
            .unwrap()
    };
    let level = |rng: &mut fastrand::Rng| match rng.u8(0..3) {
        0 => Iso::Auto,
        1 => Iso::Off,
        _ => Iso::At(rng.f32() * 1000.0 - 500.0),
    };
    let names = |rng: &mut fastrand::Rng| -> Option<Vec<String>> {
        match rng.u8(0..3) {
            0 => None,
            1 => Some(Vec::new()),
            _ => Some((0..rng.usize(1..4)).map(|_| name(rng)).collect()),
        }
    };
    let maybe = |rng: &mut fastrand::Rng| rng.bool().then(|| word(rng));
    let source = match rng.u8(0..3) {
        0 => None,
        1 => Some(Source::Store {
            url: word(rng),
            server: maybe(rng),
        }),
        _ => Some(Source::Server { url: word(rng) }),
    };
    let mut d = Document::new(source);
    d.geometry = maybe(rng);
    d.builder = maybe(rng);
    d.slide = maybe(rng);
    d.run.scene = rng.bool().then(|| name(rng));
    // the valid range of workers, its two ends drawn often
    d.run.workers = rng.bool().then(|| match rng.u8(0..4) {
        0 => 0,
        1 => 256,
        _ => rng.u32(0..=256),
    });
    let n = rng.usize(1..=MAX_PANELS);
    d.panels = (0..n)
        .map(|_| Panel {
            variable: if rng.u8(0..4) == 0 {
                String::new()
            } else {
                word(rng)
            },
            settings: PanelSettings {
                colormap: [
                    Colormap::Viridis,
                    Colormap::Cividis,
                    Colormap::Magma,
                    Colormap::Diverging,
                    Colormap::Grey,
                ][rng.usize(..5)],
                range: match rng.u8(0..3) {
                    0 => RangeMode::AllTimes,
                    1 => RangeMode::ThisTime,
                    _ => RangeMode::Fixed {
                        lo: number(rng),
                        hi: number(rng),
                    },
                },
                log: [None, Some(true), Some(false)][rng.usize(..3)],
                view: if rng.bool() {
                    ViewKind::TwoD
                } else {
                    ViewKind::ThreeD
                },
                mode: [Mode3d::Cutaway, Mode3d::Iso, Mode3d::Volume][rng.usize(..3)],
                iso: [level(rng), level(rng), level(rng)],
                edges: [None, Some(true), Some(false)][rng.usize(..3)],
                tags: names(rng),
                vectors: match rng.u8(0..3) {
                    0 => VectorOverlay::Off,
                    1 => VectorOverlay::Velocity,
                    _ => VectorOverlay::Flux(name(rng)),
                },
                pressure_lines: rng.bool(),
                arrows: rng.bool(),
                flow_lines: rng.bool(),
                arrows_opacity: share(rng),
                vessel_style: [VesselStyle::Tubes, VesselStyle::Lines, VesselStyle::Off]
                    [rng.usize(..3)],
                vessel_colour: if rng.bool() {
                    VesselColour::Lumen
                } else {
                    VesselColour::Tree
                },
            },
        })
        .collect();
    let s = &mut d.shared;
    s.time = rng.bool().then(|| number(rng));
    s.camera = rng.bool().then(|| CameraState {
        target: [tenth(rng), tenth(rng), tenth(rng)],
        yaw: f64::from(rng.i32(-1799..=1800)) / 10.0,
        pitch: f64::from(rng.i32(-890..=890)) / 10.0,
        distance: f64::from(rng.u32(1..2_000_000)) / 10.0,
    });
    s.slice.axis = [Axis::X, Axis::Y, Axis::Z][rng.usize(..3)];
    for at in &mut s.slice.position_um {
        *at = rng.bool().then(|| tenth(rng));
    }
    s.view2d = rng.bool().then(|| View2d {
        axis: s.slice.axis,
        centre_um: [tenth(rng), tenth(rng)],
        um_per_point: format!("{}e{}", rng.u32(1000..10_000), rng.i32(-9..2))
            .parse()
            .unwrap(),
    });
    s.pins = (0..rng.usize(0..=MAX_PINS))
        .map(|_| {
            (0..if rng.bool() { 2 } else { 3 })
                .map(|_| tenth(rng))
                .collect()
        })
        .collect();
    s.clip = rng.bool();
    s.side = if rng.bool() { Side::Low } else { Side::High };
    s.tissue_opacity = share(rng);
    s.vessel_opacity = share(rng);
    s.trees = names(rng);
    s.whole_trees = rng.bool();
    s.loop_ = rng.bool();
    s.speed = [0.5, 1.0, 2.0, 5.0, 10.0, 0.25][rng.usize(..6)];
    s.budget_mib = rng.bool().then(|| rng.u32(1..4096));
    s.theme = [
        None,
        Some(Theme::Light),
        Some(Theme::Dark),
        Some(Theme::Contrast),
    ][rng.usize(..4)];
    s.autoplay = rng.bool();
    s.geometry_shown = rng.bool();
    s.slide_shown = rng.bool();
    s.slide_opacity = share(rng);
    s.data_over_slide = share(rng);
    s.data_shown = rng.bool();
    s.bounds_shown = rng.bool();
    s.areas_filled = [None, Some(true), Some(false)][rng.usize(..3)];
    s.totals = rng.bool().then(|| {
        let mut slots: Vec<String> = (0..rng.usize(..5))
            .map(|i| {
                if rng.bool() {
                    format!("glucose.amount.t{i}")
                } else {
                    String::new()
                }
            })
            .collect();
        // (the free places after the last name are not a part of the choice)
        while slots.last().is_some_and(String::is_empty) {
            slots.pop();
        }
        slots
    });
    d
}

#[test]
fn every_document_of_the_grammar_round_trips_through_the_query() {
    let mut rng = fastrand::Rng::with_seed(0x5eed_1d0c);
    for case in 0..4000 {
        let d = random_document(&mut rng);
        let query = d.to_query();
        let (back, notes) = Document::from_query(&query);
        assert!(notes.is_empty(), "case {case}: {query}: {notes:?}");
        assert_eq!(back, d, "case {case}: {query}");
        // written again, the same query
        assert_eq!(back.to_query(), query, "case {case}");
        // and over the defaults of another kind of store (its own taken from the first panel
        // and the shared settings of another document)
        let base = random_base(&mut rng);
        let query = d.to_query_over(&base);
        let (back, notes) = Document::from_pairs_over(&base, pairs_of(&query));
        assert!(notes.is_empty(), "case {case}: {query}: {notes:?}");
        assert_eq!(back.panels, d.panels, "case {case}: {query}");
        assert_eq!(back.shared, d.shared, "case {case}: {query}");
        assert_eq!(back.to_query_over(&base), query, "case {case}");
    }
}

/// The defaults of a kind of store: values only (what is none in a document, as the store's
/// own edges or all its tags, is the store's and no kind's).
fn random_base(rng: &mut fastrand::Rng) -> Document {
    let mut base = random_document(rng);
    for panel in &mut base.panels {
        panel.settings.edges = None;
        panel.settings.log = None;
        panel.settings.tags = None;
    }
    let s = &mut base.shared;
    s.time = None;
    s.camera = None;
    s.view2d = None;
    s.pins.clear();
    s.trees = None;
    s.theme = None;
    s.budget_mib = None;
    s.areas_filled = None;
    s.totals = None;
    base
}

#[test]
fn a_kind_of_stores_defaults_are_left_out_and_others_said() {
    // a 3D geometry alone is shown in 3D, unclipped: its link says only what differs
    let mut base = Document::new(None);
    base.panels[0].settings.view = ViewKind::ThreeD;
    base.shared.clip = false;
    let (d, notes) = Document::from_pairs_over(&base, pairs_of("store=/g.zarr"));
    assert!(notes.is_empty());
    assert_eq!(d.panels[0].settings.view, ViewKind::ThreeD);
    assert!(!d.shared.clip);
    assert_eq!(d.to_query_over(&base), "store=/g.zarr");
    // the user's 2D, clipped view
    let (d, _) = Document::from_pairs_over(&base, pairs_of("store=/g.zarr&p1.view=2d&clip=1"));
    assert_eq!(d.panels[0].settings.view, ViewKind::TwoD);
    assert!(d.shared.clip);
    assert_eq!(d.to_query_over(&base), "store=/g.zarr&p1.view=2d&clip=1");
}

#[test]
fn a_store_keeps_the_server_it_was_opened_from() {
    for query in [
        "store=http://h/stores/a.zarr&server=http://h/",
        "server=http://h/&store=http://h/stores/a.zarr",
    ] {
        let (d, notes) = notes_of(query);
        assert!(notes.is_empty());
        assert_eq!(
            d.source,
            Some(Source::Store {
                url: "http://h/stores/a.zarr".to_owned(),
                server: Some("http://h/".to_owned()),
            })
        );
        assert_eq!(
            d.to_query(),
            "store=http://h/stores/a.zarr&server=http://h/"
        );
    }
}

#[test]
fn every_axis_keeps_its_slice_position() {
    let (d, notes) = notes_of("slice=y:40,x:12.5,z:-3");
    assert!(notes.is_empty());
    assert_eq!(d.shared.slice.axis, Axis::Y);
    assert_eq!(
        d.shared.slice.position_um,
        [Some(12.5), Some(40.0), Some(-3.0)]
    );
    assert_eq!(d.to_query(), "slice=y:40,x:12.5,z:-3");
    // the axis shown at the middle, another's position kept
    let (d, _) = notes_of("slice=x,z:7");
    assert_eq!(d.to_query(), "slice=x,z:7");
    // another axis without its position is not one
    let (d, notes) = notes_of("slice=x,z");
    assert_eq!(d.shared.slice, Default::default());
    assert_eq!(notes.len(), 1, "{notes:?}");
}

#[test]
fn the_slides_and_the_geometrys_look_are_in_the_link() {
    let (d, notes) = notes_of("geometry.shown=0&slide.shown=0&slide.opacity=0.4");
    assert!(notes.is_empty());
    assert!(!d.shared.geometry_shown);
    assert!(!d.shared.slide_shown);
    assert_eq!(d.shared.slide_opacity, 0.4);
    assert_eq!(
        d.to_query(),
        "geometry.shown=0&slide.shown=0&slide.opacity=0.4"
    );
    let (_, notes) = notes_of("slide.opacity=2");
    assert_eq!(
        notes,
        ["The link's slide.opacity=2 is not a share from 0 to 1, so the slide is opaque."]
    );
}

#[test]
fn what_the_layers_hide_the_areas_and_the_totals_are_in_the_link() {
    let link = "slide.data=0.45&data.shown=0&bounds.shown=0&geometry.areas=outlined\
                &totals=glucose.balance,,glucose.amount.cells";
    let (d, notes) = notes_of(link);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(d.shared.data_over_slide, 0.45);
    assert!(!d.shared.data_shown && !d.shared.bounds_shown);
    assert_eq!(d.shared.areas_filled, Some(false));
    assert_eq!(
        d.shared.totals.as_deref(),
        Some(
            &[
                "glucose.balance".to_owned(),
                String::new(),
                "glucose.amount.cells".to_owned()
            ][..]
        )
    );
    assert_eq!(d.to_query(), link);
    // none of the totals is a choice too, and the free places at the end are not kept
    for (given, written) in [
        ("totals=none", "totals=none"),
        ("totals=a,,", "totals=a"),
        ("geometry.areas=filled", "geometry.areas=filled"),
    ] {
        let (d, notes) = notes_of(given);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(d.to_query(), written);
    }
    // what is not understood is said, with what is shown in its place
    let said = |link: &str| notes_of(link).1;
    assert_eq!(
        said("geometry.areas=1"),
        [
            "The link's geometry.areas=1 is not filled or outlined, so the areas are filled where \
          nothing is drawn under them."
        ]
    );
    assert_eq!(
        said("data.shown=no"),
        ["The link's data.shown=no is not 1 or 0, so the data shows."]
    );
    assert_eq!(
        said("bounds.shown=2"),
        ["The link's bounds.shown=2 is not 1 or 0, so the bounds show."]
    );
    assert_eq!(
        said("slide.data=7"),
        [
            "The link's slide.data=7 is not a share from 0 to 1, so the data over a slide lets it \
          show through."
        ]
    );
}

#[test]
fn a_store_urls_own_query_stays_part_of_it() {
    let store = "https://bucket.s3/a.zarr?X-Amz-Signature=ab%2Fc&X-Amz-Expires=60";
    let mut d = Document::new(Some(Source::Store {
        url: store.to_owned(),
        server: None,
    }));
    d.shared.time = Some(2.0);
    let query = d.to_query();
    assert!(!query.contains("&X-Amz"), "{query}");
    let (back, notes) = Document::from_query(&query);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(back.source, d.source);
    assert_eq!(back.shared.time, Some(2.0));
}

#[test]
fn the_hcc_demos_inputs_are_left_out_of_other_pages() {
    // a store's page, and the lobule's run: hcc.* does nothing there, said once and left out
    for (query, page) in [
        (
            "store=http%3A%2F%2Fh%2Fr.zarr&hcc.dose=5&hcc.grid=40",
            "store=http://h/r.zarr",
        ),
        ("hcc.grid=40&scene=lobule2d&hcc.dose=12", "scene=lobule2d"),
    ] {
        let (d, notes) = notes_of(query);
        assert_eq!(
            notes,
            [format!(
                "The link's {} are the HCC demo's inputs (scene=hcc), so they are left out.",
                if query.starts_with("store") {
                    "hcc.dose and hcc.grid"
                } else {
                    "hcc.grid and hcc.dose"
                }
            )],
            "{query}"
        );
        assert!(d.run.hcc.is_empty(), "{query}");
        assert_eq!(d.to_query(), page, "{query}");
    }
    // one, out of bounds too: left out, not read
    let (_, notes) = notes_of("scene=slab3d&hcc.dose=99");
    assert_eq!(
        notes,
        ["The link's hcc.dose is the HCC demo's input (scene=hcc), so it is left out."]
    );
    // the HCC demo's page keeps them, wherever its scene comes
    let (d, notes) = notes_of("hcc.grid=40&scene=hcc&hcc.dose=12");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(d.to_query(), "scene=hcc&hcc.grid=40&hcc.dose=12");
}

#[test]
fn the_lobule_demos_inputs_are_read_within_their_bounds_on_its_pages() {
    let (d, notes) = notes_of("scene=lobule2d&lobule.rings=9&lobule.jitter=0.123&lobule.minutes=0");
    assert_eq!(
        notes,
        [
            "The link's lobule.rings=9 is not a whole number of rings from 0 to 4, so the lobule \
             has none.",
            "The link's lobule.minutes=0 is not a whole number of minutes from 1 to 1440, so the \
             run is 30 min."
        ]
    );
    let (_, notes) = notes_of(
        "scene=lobule2d&lobule.radius=900&lobule.central=0&lobule.portal=300&lobule.wall=1&\
         lobule.interior=500&lobule.seed=x&lobule.jitter=1",
    );
    assert_eq!(
        notes,
        [
            "The link's lobule.radius=900 is not a radius from 100 to 600 um, so the radius is \
             300 um.",
            "The link's lobule.central=0 is not a radius from 1 to 200 um, so the central vein's \
             radius is 30 um.",
            "The link's lobule.portal=300 is not a radius from 1 to 200 um, so the portal veins' \
             radius is 25 um.",
            "The link's lobule.wall=1 is not a size from 2 to 100 um, so the walls' elements are \
             8 um.",
            "The link's lobule.interior=500 is not a size from 2 to 200 um, so the interior's \
             elements are 30 um.",
            "The link's lobule.seed=x is not a whole number from 0 to 9999, so the seed 0 is used.",
            "The link's lobule.jitter=1 is not a jitter from 0 to 0.25, so its veins are not \
             moved."
        ]
    );
    assert_eq!(d.run.lobule.jitter, Some(0.12));
    assert_eq!(d.to_query(), "scene=lobule2d&lobule.jitter=0.12");
    // another page: left out
    let (d, notes) = notes_of("scene=hcc&lobule.radius=200&lobule.minutes=60");
    assert_eq!(
        notes,
        [
            "The link's lobule.radius is the 2D lobule's input (scene=lobule2d), so it is left \
             out.",
            "The link's lobule.minutes is the lobule demo's input (scene=lobule2d, slab3d or \
             slab3d150), so it is left out."
        ]
    );
    assert!(d.run.lobule.is_empty());
    assert_eq!(d.to_query(), "scene=hcc");
}
