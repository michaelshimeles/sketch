//! Layer and backdrop filters through the headless GPU renderer, PNG export and SVG export.
//! Renders are saved under `.artifacts/style-filters/` (ignored by git).

mod common;

use common::gpu;
use sketch_rs::geom::{Rect, V2, v2};
use sketch_rs::io::{png, svg};
use sketch_rs::model::{Color, Document, Filter, FilterKind, Node, NodeId, NodeKind, Paint, Style};
use std::path::PathBuf;

const SCALE: f64 = 2.0;

fn add(doc: &mut Document, kind: NodeKind, rect: Rect, style: impl FnOnce(&mut Style)) -> NodeId {
    let id = doc.alloc_id();
    let mut n = Node::new(id, kind, rect);
    style(&mut n.style);
    doc.nodes.insert(id, n);
    doc.root.push(id);
    id
}

fn page() -> Document {
    let mut doc = Document::default();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(0.0, 0.0, 200.0, 200.0),
        |s| s.fills = vec![Paint::solid(Color::WHITE)],
    );
    doc
}

fn flt(kind: FilterKind, value: f64) -> Filter {
    Filter {
        kind,
        value,
        visible: true,
    }
}

struct Shot {
    img: image::RgbaImage,
    origin: V2,
}

impl Shot {
    fn at(&self, x: f64, y: f64) -> [u8; 4] {
        let p = (v2(x, y) - self.origin) * SCALE;
        self.img.get_pixel(p.x as u32, p.y as u32).0
    }
}

fn render(name: &str, doc: &Document) -> Shot {
    let g = gpu().expect("checked by caller");
    let b = svg::export_bounds(doc, &doc.root).unwrap();
    let img = png::render(g, doc, None, SCALE, Some(Color::WHITE)).unwrap();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".artifacts/style-filters");
    std::fs::create_dir_all(&dir).unwrap();
    img.save(dir.join(name)).unwrap();
    Shot {
        img,
        origin: b.min(),
    }
}

#[test]
fn blur_grays_the_edge_and_keeps_the_center() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(60.0, 60.0, 80.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::BLACK)];
            s.filters = vec![flt(FilterKind::Blur, 8.0)];
        },
    );
    let s = render("blur.png", &doc);
    assert!(s.at(100.0, 100.0)[0] < 3, "{:?}", s.at(100.0, 100.0));
    let edge = s.at(60.0, 100.0)[0];
    assert!((90..170).contains(&edge), "edge {edge}");
    for dx in [-6.0, 6.0] {
        let v = s.at(60.0 + dx, 100.0)[0];
        assert!((4..250).contains(&v), "at {dx}: {v}");
    }
    assert!(s.at(60.0 - 30.0, 100.0)[0] > 250);
    assert!(s.at(0.0, 0.0)[0] > 250);
}

#[test]
fn grayscale_and_invert_change_colors() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(10.0, 10.0, 60.0, 60.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(255, 0, 0))];
            s.filters = vec![flt(FilterKind::Grayscale, 100.0)];
        },
    );
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(100.0, 100.0, 60.0, 60.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.filters = vec![flt(FilterKind::Invert, 100.0)];
        },
    );
    let s = render("color.png", &doc);
    let p = s.at(40.0, 40.0);
    assert!(
        (p[0] as i32 - p[1] as i32).abs() < 3 && (p[1] as i32 - p[2] as i32).abs() < 3,
        "{p:?}"
    );
    assert!((40..70).contains(&p[0]), "{p:?}");
    let q = s.at(130.0, 130.0);
    assert!(q[0] < 3 && q[1] < 3 && q[2] < 3, "{q:?}");
    // A hidden filter does nothing.
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(10.0, 10.0, 60.0, 60.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(255, 0, 0))];
            s.filters = vec![Filter {
                visible: false,
                ..flt(FilterKind::Grayscale, 100.0)
            }];
        },
    );
    assert_eq!(render("hidden.png", &doc).at(40.0, 40.0)[1], 0);
}

#[test]
fn backdrop_blur_blurs_only_inside_the_layer() {
    let Some(_) = gpu() else { return };
    let mut doc = Document::default();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(0.0, 0.0, 200.0, 200.0),
        |s| s.fills = vec![Paint::solid(Color::WHITE)],
    );
    for i in 0..25 {
        add(
            &mut doc,
            NodeKind::Rect,
            Rect::new(i as f64 * 8.0, 0.0, 4.0, 200.0),
            |s| s.fills = vec![Paint::solid(Color::BLACK)],
        );
    }
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(60.0, 60.0, 80.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgba(255, 255, 255, 10))];
            s.backdrop_filters = vec![flt(FilterKind::Blur, 16.0)];
        },
    );
    let s = render("backdrop.png", &doc);
    assert!(s.at(2.0, 20.0)[0] < 10);
    assert!(s.at(6.0, 20.0)[0] > 245);
    assert!(s.at(2.0, 180.0)[0] < 10);
    for x in [90.0, 92.0, 94.0, 96.0, 98.0, 100.0] {
        let v = s.at(x, 100.0)[0];
        assert!((90..190).contains(&v), "x {x}: {v}");
    }
}

#[test]
fn filtered_frame_filters_its_children() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    let f = add(
        &mut doc,
        NodeKind::Frame { clip: false },
        Rect::new(20.0, 20.0, 100.0, 100.0),
        |s| s.filters = vec![flt(FilterKind::Invert, 100.0)],
    );
    let id = doc.alloc_id();
    let mut child = Node::new(id, NodeKind::Rect, Rect::new(10.0, 10.0, 40.0, 40.0));
    child.style.fills = vec![Paint::solid(Color::WHITE)];
    child.parent = Some(f);
    doc.nodes.insert(id, child);
    doc.nodes.get_mut(&f).unwrap().children.push(id);
    let s = render("frame.png", &doc);
    let p = s.at(45.0, 45.0);
    assert!(p[0] < 3, "{p:?}");
}

#[test]
fn svg_export_writes_filter_chains() {
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(60.0, 60.0, 80.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(255, 0, 0))];
            s.filters = vec![
                flt(FilterKind::Blur, 8.0),
                flt(FilterKind::Grayscale, 100.0),
            ];
            s.backdrop_filters = vec![flt(FilterKind::Blur, 4.0)];
        },
    );
    let out = svg::export(&doc, None, Some(Color::WHITE)).unwrap();
    assert!(out.contains("feGaussianBlur"), "{out}");
    assert!(out.contains("stdDeviation=\"4\""));
    assert!(out.contains("feColorMatrix"));
    assert!(out.contains("filter=\"url(#"));
    assert!(out.contains("backdrop-filter"), "dropped note");
    let tree = usvg::Tree::from_str(&out, &usvg::Options::default()).expect("valid svg");
    let mut pm = resvg::tiny_skia::Pixmap::new(
        tree.size().width().ceil() as u32,
        tree.size().height().ceil() as u32,
    )
    .unwrap();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pm.as_mut(),
    );
    let b = svg::export_bounds(&doc, &doc.root).unwrap();
    let c = pm
        .pixel((100.0 - b.x) as u32, (100.0 - b.y) as u32)
        .unwrap();
    assert!((c.red() as i32 - c.green() as i32).abs() < 4, "{c:?}");
    assert!(c.red() > 20 && c.red() < 120, "{c:?}");
}

/// Layer filters and Drop-mode shadows on one layer share one SVG `filter` attribute and one
/// CSS `filter` value, blur first and drop-shadow last, as CSS orders them.
#[test]
fn layer_filters_and_drop_shadows_share_one_filter() {
    use sketch_rs::model::Shadow;
    let mut doc = page();
    let id = add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(60.0, 60.0, 80.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(255, 0, 0))];
            s.filters = vec![flt(FilterKind::Blur, 4.0)];
            s.shadows = vec![Shadow {
                drop: true,
                ..Shadow::default()
            }];
        },
    );
    let out = svg::export(&doc, None, Some(Color::WHITE)).unwrap();
    let g = out
        .lines()
        .find(|l| l.contains(&format!("id=\"n{}\"", id.0)))
        .expect("layer group");
    assert_eq!(g.matches(" filter=").count(), 1, "{g}");
    let blur = out.find("<feGaussianBlur").expect("blur");
    let drop = out.find("<feDropShadow").expect("drop shadow");
    assert!(blur < drop, "blur runs before the drop shadow: {out}");
    usvg::Tree::from_str(&out, &usvg::Options::default()).expect("valid svg");

    let css = sketch_rs::mcp::css::computed(doc.get(id).unwrap(), None, true);
    assert_eq!(
        css["filter"],
        "blur(4px) drop-shadow(0px 4px 8px rgba(0, 0, 0, 0.251))"
    );
    assert!(!css.contains_key("boxShadow"));
}

/// A black page with a 60x60 white square at (20, 20), and `setup` applied to the square.
fn dim_square(setup: impl FnOnce(&mut Style)) -> Document {
    let mut doc = Document::default();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(0.0, 0.0, 100.0, 100.0),
        |s| s.fills = vec![Paint::solid(Color::BLACK)],
    );
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(20.0, 20.0, 60.0, 60.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            setup(s);
        },
    );
    doc
}

#[test]
fn opacity_applies_after_the_filters() {
    let Some(_) = gpu() else { return };
    // CSS: brightness(50%) turns white into 50% gray, then 50% opacity over black gives 25%.
    let doc = dim_square(|s| {
        s.opacity = 0.5;
        s.filters = vec![flt(FilterKind::Brightness, 50.0)];
    });
    let p = render("opacity-brightness.png", &doc).at(50.0, 50.0);
    assert!((60..=68).contains(&p[0]), "{p:?}");
    // Invert then 50% opacity: a white layer inverts to black, over black stays black; over a
    // white page it must come out mid gray, not the baked-then-inverted value.
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(60.0, 60.0, 80.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.opacity = 0.5;
            s.filters = vec![flt(FilterKind::Invert, 100.0)];
        },
    );
    let p = render("opacity-invert.png", &doc).at(100.0, 100.0);
    assert!((120..=135).contains(&p[0]), "{p:?}");
}

#[test]
fn a_filtered_frames_opacity_covers_overlapping_children_once() {
    let Some(_) = gpu() else { return };
    let mut doc = Document::default();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(0.0, 0.0, 200.0, 200.0),
        |s| s.fills = vec![Paint::solid(Color::BLACK)],
    );
    let f = add(
        &mut doc,
        NodeKind::Frame { clip: false },
        Rect::new(20.0, 20.0, 120.0, 120.0),
        |s| {
            s.opacity = 0.5;
            s.filters = vec![flt(FilterKind::Brightness, 100.0)];
        },
    );
    for r in [
        Rect::new(0.0, 0.0, 80.0, 80.0),
        Rect::new(20.0, 20.0, 80.0, 80.0),
    ] {
        let id = doc.alloc_id();
        let mut child = Node::new(id, NodeKind::Rect, r);
        child.style.fills = vec![Paint::solid(Color::WHITE)];
        child.parent = Some(f);
        doc.nodes.insert(id, child);
        doc.nodes.get_mut(&f).unwrap().children.push(id);
    }
    let s = render("opacity-group.png", &doc);
    // Where the two children overlap the frame still shows one 50% layer, not 75%.
    let one = s.at(30.0, 30.0)[0];
    let both = s.at(60.0, 60.0)[0];
    assert!((120..=135).contains(&one), "{one}");
    assert!((120..=135).contains(&both), "{both}");
}

#[test]
fn a_blurred_layer_gets_a_pass_no_larger_than_its_bounds_plus_reach() {
    use sketch_rs::render::filters::{self, pass_rect};
    use sketch_rs::render::scene::{ItemScope, SceneCache};
    let mut doc = Document::default();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(0.0, 0.0, 1600.0, 1000.0),
        |s| s.fills = vec![Paint::solid(Color::WHITE)],
    );
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(700.0, 400.0, 20.0, 20.0),
        |s| {
            s.fills = vec![Paint::solid(Color::BLACK)];
            s.filters = vec![flt(FilterKind::Blur, 8.0)];
        },
    );
    let items = SceneCache::default().items(&doc, None, 1.0, None);
    let scope = items
        .iter()
        .find_map(|i| match &i.scope {
            ItemScope::Begin(s) => Some(s.clone()),
            _ => None,
        })
        .expect("the blurred layer is a scope");
    let reach = filters::reach(&scope.filters);
    assert_eq!(reach, 12.0);
    let b = scope.bounds.expect("bounds");
    assert!(
        (b.w - 44.0).abs() < 1.0 && (b.h - 44.0).abs() < 1.0,
        "{b:?}"
    );
    // At 2x device scale in a 1600x1000 viewport the pass is the bounds plus a px of margin.
    let vp = Rect::new(0.0, 0.0, 1600.0, 1000.0);
    let r = pass_rect(b, vp, 2.0, [3200, 2000]).expect("on screen");
    assert!(r[2] <= 44 * 2 + 4 && r[3] <= 44 * 2 + 4, "{r:?}");
    assert!(r[2] * r[3] < 3200 * 2000 / 100, "{r:?}");
    // Off screen or past the viewport: no pass at all.
    assert!(pass_rect(Rect::new(2000.0, 0.0, 40.0, 40.0), vp, 2.0, [3200, 2000]).is_none());
    let clipped = pass_rect(Rect::new(1590.0, 990.0, 40.0, 40.0), vp, 2.0, [3200, 2000]).unwrap();
    assert!(clipped[0] + clipped[2] <= 3200 && clipped[1] + clipped[3] <= 2000);
}
