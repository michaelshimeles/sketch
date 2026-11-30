//! Per-shadow Box / Drop mode, chained drop shadows, clipping and the PDF export.
//! Renders are saved under `.artifacts/fix-shadows/` (ignored by git) for review.

mod common;

use common::gpu;
use sketch_rs::geom::{Rect, V2, v2};
use sketch_rs::io::{pdf, png, svg};
use sketch_rs::mcp::css;
use sketch_rs::model::{Color, Document, Node, NodeId, NodeKind, Paint, Shadow, Style};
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

fn add_child(
    doc: &mut Document,
    parent: NodeId,
    kind: NodeKind,
    rect: Rect,
    style: impl FnOnce(&mut Style),
) -> NodeId {
    let id = doc.alloc_id();
    let mut n = Node::new(id, kind, rect);
    n.parent = Some(parent);
    style(&mut n.style);
    doc.nodes.insert(id, n);
    doc.nodes.get_mut(&parent).unwrap().children.push(id);
    id
}

/// A white page behind the test shapes.
fn page() -> Document {
    let mut doc = Document::default();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(0.0, 0.0, 400.0, 300.0),
        |s| s.fills = vec![Paint::solid(Color::WHITE)],
    );
    doc
}

fn shadow(drop: bool, x: f64, y: f64, blur: f64, color: Color) -> Shadow {
    Shadow {
        x,
        y,
        blur,
        spread: 0.0,
        color,
        drop,
        ..Shadow::default()
    }
}

fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".artifacts/fix-shadows");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn render(name: &str, doc: &Document) -> (image::RgbaImage, V2) {
    let g = gpu().expect("checked by caller");
    let b = svg::export_bounds(doc, &doc.root).unwrap();
    let img = png::render(g, doc, None, SCALE, Some(Color::WHITE)).unwrap();
    img.save(out_dir().join(name)).unwrap();
    (img, b.min())
}

fn px(img: &image::RgbaImage, origin: V2, x: f64, y: f64) -> [u8; 4] {
    let p = (v2(x, y) - origin) * SCALE;
    img.get_pixel(p.x as u32, p.y as u32).0
}

fn lum(p: [u8; 4]) -> u32 {
    (p[0] as u32 + p[1] as u32 + p[2] as u32) / 3
}

fn rect_node() -> Node {
    Node::new(NodeId(9), NodeKind::Rect, Rect::new(0.0, 0.0, 40.0, 40.0))
}

#[test]
fn a_box_and_a_drop_shadow_round_trip_through_css() {
    let mut n = rect_node();
    n.style.shadows = vec![
        shadow(false, 0.0, 6.0, 10.0, Color::rgba(0, 0, 255, 128)),
        shadow(true, 4.0, 4.0, 2.0, Color::rgba(255, 0, 0, 255)),
    ];
    let c = css::computed(&n, None, true);
    assert!(
        c["filter"]
            .as_str()
            .unwrap()
            .starts_with("drop-shadow(4px 4px 2px")
    );
    let box_css = c["boxShadow"].as_str().unwrap();
    assert!(box_css.contains("0px 6px 10px 0px"), "{box_css}");
    assert!(
        !box_css.contains("4px 4px"),
        "the drop shadow is not a box shadow"
    );

    // Both properties back onto a fresh layer: one Box and one Drop shadow.
    let mut m = rect_node();
    let styles = format!(
        "box-shadow: {}; filter: {}",
        box_css,
        c["filter"].as_str().unwrap()
    );
    let a = css::apply(
        &mut m,
        &css::parse_inline(&styles),
        &css::Context::default(),
    );
    assert!(a.ignored.is_empty(), "{:?}", a.ignored);
    let kinds: Vec<bool> = m.style.shadows.iter().map(|s| s.drop).collect();
    assert_eq!(kinds, vec![false, true]);
    assert_eq!((m.style.shadows[1].x, m.style.shadows[1].blur), (4.0, 2.0));

    // Setting one property leaves the other kind alone.
    css::apply(
        &mut m,
        &css::parse_inline("box-shadow: none"),
        &css::Context::default(),
    );
    assert_eq!(m.style.shadows.len(), 1);
    assert!(m.style.shadows[0].drop);
    css::apply(
        &mut m,
        &css::parse_inline("box-shadow: 1px 2px 3px 4px #000000; filter: none"),
        &css::Context::default(),
    );
    assert_eq!(m.style.shadows.len(), 1);
    assert!(!m.style.shadows[0].drop);
    assert_eq!(m.style.shadows[0].spread, 4.0);
}

#[test]
fn a_box_and_a_drop_shadow_both_draw() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(150.0, 100.0, 80.0, 60.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.shadows = vec![
                // Box shadow to the left, drop shadow to the right.
                shadow(false, -40.0, 0.0, 6.0, Color::rgba(0, 0, 0, 255)),
                shadow(true, 40.0, 0.0, 6.0, Color::rgba(255, 0, 0, 255)),
            ];
        },
    );
    let (img, o) = render("box_and_drop.png", &doc);
    let left = px(&img, o, 120.0, 130.0);
    let right = px(&img, o, 260.0, 130.0);
    assert!(
        lum(left) < 80 && left[0].abs_diff(left[2]) < 30,
        "box: {left:?}"
    );
    assert!(right[0] > 200 && right[1] < 80, "drop: {right:?}");
}

/// Render a layer with two drop shadows on the canvas and with resvg from its SVG export,
/// and compare the pixels.
#[test]
fn chained_drop_shadows_match_resvg() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(120.0, 90.0, 100.0, 70.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))];
            s.corner_radius = 10.0;
            s.shadows = vec![
                shadow(true, 0.0, 30.0, 8.0, Color::rgba(0, 0, 0, 220)),
                shadow(true, 40.0, 0.0, 12.0, Color::rgba(255, 0, 0, 255)),
            ];
        },
    );
    let (img, _) = render("chained_canvas.png", &doc);
    let svg_text = svg::export(&doc, None, Some(Color::WHITE)).unwrap();
    let tree = resvg::usvg::Tree::from_str(&svg_text, &resvg::usvg::Options::default()).unwrap();
    let mut pm = resvg::tiny_skia::Pixmap::new(img.width(), img.height()).expect("pixmap");
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(SCALE as f32, SCALE as f32),
        &mut pm.as_mut(),
    );
    pm.save_png(out_dir().join("chained_resvg.png")).unwrap();
    let (mut worst, mut off, mut total, mut sum) = (0u32, 0usize, 0usize, 0u64);
    // Hard edges (the layer's own rounded corners) can differ by antialiasing alone.
    for (x, y, p) in img.enumerate_pixels() {
        let q = pm.pixel(x, y).unwrap();
        // The page is opaque, so the demultiplied values are the colors.
        let d = (0..3)
            .map(|k| (p.0[k] as i32 - [q.red(), q.green(), q.blue()][k] as i32).unsigned_abs())
            .max()
            .unwrap();
        worst = worst.max(d);
        off += (d > 12) as usize;
        total += 1;
        sum += d as u64;
    }
    let frac = off as f64 / total as f64;
    let mean = sum as f64 / total as f64;
    eprintln!("chain vs resvg: worst {worst}, off {frac:.4}, mean {mean:.3}");
    assert!(
        frac < 0.01,
        "{:.2}% of pixels differ by more than 12",
        frac * 100.0
    );
    assert!(mean < 1.0, "mean difference {mean}");
}

#[test]
fn a_drop_shadow_in_a_clipping_frame_stays_inside_it() {
    let Some(_) = gpu() else { return };
    for chained in [false, true] {
        let mut doc = page();
        let f = add(
            &mut doc,
            NodeKind::Frame { clip: true },
            Rect::new(50.0, 50.0, 120.0, 100.0),
            |s| s.fills = vec![Paint::solid(Color::WHITE)],
        );
        add_child(
            &mut doc,
            f,
            NodeKind::Rect,
            Rect::new(20.0, 20.0, 60.0, 40.0),
            |s| {
                s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))];
                let mut list = vec![shadow(true, 0.0, 60.0, 4.0, Color::rgba(0, 0, 0, 255))];
                if chained {
                    list.push(shadow(true, 0.0, 20.0, 4.0, Color::rgba(0, 0, 0, 255)));
                }
                s.shadows = list;
            },
        );
        let name = if chained {
            "clip_chain.png"
        } else {
            "clip_drop.png"
        };
        let (img, o) = render(name, &doc);
        // Inside the frame the shadow shows (child spans y 70..110, shadow 130..170).
        assert!(
            lum(px(&img, o, 100.0, 140.0)) < 100,
            "shadow inside the frame"
        );
        // Below the frame's bottom edge (y = 150) the page is untouched.
        for y in [155.0, 165.0, 175.0] {
            assert_eq!(
                px(&img, o, 100.0, y),
                [255, 255, 255, 255],
                "chained {chained}: shadow leaked below the frame at y {y}"
            );
        }
    }
}

#[test]
fn a_frames_drop_shadow_ignores_children_that_are_clipped_away() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    let f = add(
        &mut doc,
        NodeKind::Frame { clip: true },
        Rect::new(50.0, 50.0, 100.0, 80.0),
        |s| {
            s.fills.clear();
            s.shadows = vec![shadow(true, 0.0, 30.0, 0.0, Color::rgba(255, 0, 0, 255))];
        },
    );
    // Mostly outside the frame: only the part inside the frame casts.
    add_child(
        &mut doc,
        f,
        NodeKind::Rect,
        Rect::new(60.0, 20.0, 100.0, 40.0),
        |s| s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))],
    );
    let (img, o) = render("clip_frame_shadow.png", &doc);
    // The child spans x 110..210 and y 70..110, the frame x 50..150. The shadow sits 30 lower.
    let inside = px(&img, o, 130.0, 125.0);
    assert!(
        inside[0] > 200 && inside[1] < 60,
        "shadow under the clipped part: {inside:?}"
    );
    let outside = px(&img, o, 180.0, 125.0);
    assert_eq!(
        outside,
        [255, 255, 255, 255],
        "nothing is cast from clipped-away parts"
    );
}

fn pdf_bytes(doc: &Document) -> Vec<u8> {
    pdf::export(&pdf::pages_for(doc, None, false, Some(Color::WHITE)))
}

fn count(h: &[u8], needle: &[u8]) -> usize {
    h.windows(needle.len()).filter(|w| *w == needle).count()
}

#[test]
fn pdf_blurred_shadows_are_images_and_flat_ones_stay_vector() {
    let mut doc = page();
    let r = add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(100.0, 100.0, 100.0, 60.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))];
            s.shadows = vec![shadow(false, 0.0, 10.0, 12.0, Color::rgba(0, 0, 0, 160))];
        },
    );
    let base = count(
        &pdf_bytes(&{
            let mut d = doc.clone();
            d.nodes.get_mut(&r).unwrap().style.shadows.clear();
            d
        }),
        b"/Subtype /Image",
    );
    assert_eq!(base, 0);
    let blurred = pdf_bytes(&doc);
    // A color image and its soft mask.
    assert_eq!(count(&blurred, b"/Subtype /Image"), 2, "blurred box shadow");
    assert!(count(&blurred, b"/SMask") >= 1);

    doc.nodes.get_mut(&r).unwrap().style.shadows[0].blur = 0.0;
    assert_eq!(
        count(&pdf_bytes(&doc), b"/Subtype /Image"),
        0,
        "flat shadow"
    );

    // Drop shadows are images too, one per link of the chain.
    let n = doc.nodes.get_mut(&r).unwrap();
    n.style.shadows = vec![
        shadow(true, 0.0, 10.0, 8.0, Color::rgba(0, 0, 0, 160)),
        shadow(true, 20.0, 0.0, 8.0, Color::rgba(255, 0, 0, 200)),
    ];
    assert_eq!(
        count(&pdf_bytes(&doc), b"/Subtype /Image"),
        4,
        "two drop shadows"
    );
}

#[test]
fn pdf_sample_for_review() {
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(40.0, 50.0, 100.0, 70.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))];
            s.corner_radius = 10.0;
            s.shadows = vec![shadow(false, 0.0, 14.0, 16.0, Color::rgba(0, 0, 0, 200))];
        },
    );
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(180.0, 40.0, 100.0, 70.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(0xff, 0xcc, 0x33))];
            s.corner_radius = 10.0;
            s.shadows = vec![
                shadow(true, 0.0, 30.0, 6.0, Color::rgba(0, 0, 0, 220)),
                shadow(true, 40.0, 0.0, 10.0, Color::rgba(255, 0, 0, 255)),
            ];
        },
    );
    std::fs::write(out_dir().join("pdf-shadow.pdf"), pdf_bytes(&doc)).unwrap();
}
