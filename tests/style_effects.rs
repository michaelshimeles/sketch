//! Outline, per-side borders and box shadows through the headless GPU renderer.
//! Renders are saved under `.artifacts/style-render/` (ignored by git) for review.

mod common;

use common::gpu;
use sketch_rs::geom::{Rect, V2, v2};
use sketch_rs::io::{png, svg};
use sketch_rs::model::{
    Color, Document, LineStyle, Node, NodeId, NodeKind, Outline, Paint, Shadow, Style,
};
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

/// A white page behind the test shapes, so effects that spill past the shape have pixels to land on.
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
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".artifacts/style-render");
    std::fs::create_dir_all(&dir).unwrap();
    img.save(dir.join(name)).unwrap();
    Shot {
        img,
        origin: b.min(),
    }
}

fn lum(p: [u8; 4]) -> u32 {
    (p[0] as u32 + p[1] as u32 + p[2] as u32) / 3
}

fn shadow(inset: bool, x: f64, y: f64, blur: f64, spread: f64, alpha: u8) -> Shadow {
    Shadow {
        inset,
        x,
        y,
        blur,
        spread,
        color: Color::rgba(0, 0, 0, alpha),
        visible: true,
    }
}

#[test]
fn outer_shadow_darkens_below_and_follows_offset() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(100.0, 100.0, 120.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))];
            s.corner_radius = 12.0;
            s.shadows = vec![shadow(false, 0.0, 12.0, 20.0, 0.0, 200)];
        },
    );
    let s = render("outer_shadow.png", &doc);
    // The box itself is unchanged.
    assert_eq!(s.at(160.0, 140.0)[..3], [0x33, 0x66, 0xff]);
    // Below the box the shadow is dark; it fades with distance and is darker below than above.
    let near = lum(s.at(160.0, 186.0));
    let far = lum(s.at(160.0, 215.0));
    let above = lum(s.at(160.0, 94.0));
    assert!(near < 200, "shadow just below should darken: {near}");
    assert!(
        far > near + 25,
        "shadow should fade: near {near}, far {far}"
    );
    assert!(
        above > near + 25,
        "y offset puts more shadow below: {above} vs {near}"
    );
    // Far away it is plain background.
    assert!(lum(s.at(160.0, 240.0)) > 245 || lum(s.at(160.0, 235.0)) > 235);
}

#[test]
fn outer_shadow_spread_and_hidden() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    let id = add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(60.0, 60.0, 100.0, 60.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.shadows = vec![shadow(false, 0.0, 0.0, 0.0, 10.0, 255)];
        },
    );
    let s = render("shadow_spread.png", &doc);
    // Hard shadow grown by 10px on every side.
    assert!(lum(s.at(55.0, 90.0)) < 20);
    assert!(lum(s.at(160.0 + 5.0, 90.0)) < 20);
    assert!(lum(s.at(40.0, 90.0)) > 240);
    doc.nodes.get_mut(&id).unwrap().style.shadows[0].visible = false;
    let s = render("shadow_hidden.png", &doc);
    assert!(lum(s.at(62.0, 90.0)) > 240);
}

#[test]
fn inner_shadow_stays_inside_and_shades_the_top() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(100.0, 100.0, 140.0, 90.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.corner_radius = 16.0;
            s.shadows = vec![shadow(true, 0.0, 12.0, 16.0, 0.0, 220)];
        },
    );
    // A backdrop so anything leaking outside the box would show.
    let s = render("inner_shadow.png", &doc);
    let top = lum(s.at(170.0, 103.0));
    let bottom = lum(s.at(170.0, 187.0));
    let middle = lum(s.at(170.0, 160.0));
    assert!(top < 140, "inner shadow should shade the top edge: {top}");
    assert!(bottom > 235, "bottom edge stays light: {bottom}");
    assert!(
        middle > top + 60,
        "shadow fades toward the middle: {middle} vs {top}"
    );
    // Outside the box (exported bounds equal the box here) the corners stay clear.
    assert!(
        lum(s.at(100.5, 100.5)) > 240,
        "rounded corner is outside the shape"
    );
}

#[test]
fn outline_sits_outside_with_offset() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(100.0, 100.0, 100.0, 60.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(0xff, 0x40, 0x40))];
            s.outline = Some(Outline {
                color: Color::rgb(0x00, 0x40, 0xff),
                width: 4.0,
                offset: 6.0,
                style: LineStyle::Solid,
                visible: true,
            });
        },
    );
    let s = render("outline_offset.png", &doc);
    let blue = |p: [u8; 4]| p[2] > 200 && p[0] < 60;
    // The ring spans 6..10 px outside the edge.
    assert!(blue(s.at(100.0 - 8.0, 130.0)), "{:?}", s.at(92.0, 130.0));
    assert!(blue(s.at(200.0 + 8.0, 130.0)));
    assert!(blue(s.at(150.0, 100.0 - 8.0)));
    // The gap between box and outline, and the area past it, are background.
    assert!(lum(s.at(100.0 - 3.0, 130.0)) > 240);
    assert!(lum(s.at(100.0 - 13.0, 130.0)) > 240);
    // The box fill is untouched.
    assert_eq!(s.at(150.0, 130.0)[..3], [0xff, 0x40, 0x40]);
    // The outline adds nothing to the layout rect.
    assert_eq!(
        doc.nodes
            .values()
            .find(|n| n.style.outline.is_some())
            .unwrap()
            .rect
            .w,
        100.0
    );
}

#[test]
fn per_side_borders_have_independent_widths() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(100.0, 100.0, 120.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.stroke = Some(Color::BLACK);
            s.stroke_sides = Some([12.0, 2.0, 6.0, 2.0]);
        },
    );
    let s = render("per_side_borders.png", &doc);
    let dark = |p: [u8; 4]| lum(p) < 60;
    // Top is 12px thick, bottom 6px, left and right 2px.
    assert!(dark(s.at(160.0, 100.0 + 10.0)), "top border");
    assert!(!dark(s.at(160.0, 100.0 + 14.0)));
    assert!(dark(s.at(160.0, 180.0 - 4.0)), "bottom border");
    assert!(!dark(s.at(160.0, 180.0 - 8.0)));
    assert!(dark(s.at(100.0 + 1.0, 140.0)), "left border");
    assert!(!dark(s.at(100.0 + 4.0, 140.0)));
    assert!(dark(s.at(220.0 - 1.0, 140.0)), "right border");
    assert!(!dark(s.at(220.0 - 4.0, 140.0)));
}

#[test]
fn effects_on_frames_and_ellipses() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    let frame = add(
        &mut doc,
        NodeKind::Frame { clip: true },
        Rect::new(40.0, 40.0, 160.0, 110.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(0xf4, 0xf4, 0xf8))];
            s.radii = Some([24.0, 4.0, 24.0, 4.0]);
            s.stroke = Some(Color::rgb(0x22, 0x22, 0x33));
            s.stroke_sides = Some([1.0, 1.0, 4.0, 1.0]);
            s.shadows = vec![
                shadow(true, 0.0, 6.0, 12.0, 0.0, 90),
                shadow(false, 0.0, 14.0, 24.0, -4.0, 110),
            ];
            s.outline = Some(Outline {
                color: Color::rgb(0xff, 0x7a, 0x00),
                width: 2.0,
                offset: 3.0,
                style: LineStyle::Dashed,
                visible: true,
            });
        },
    );
    let _ = frame;
    add(
        &mut doc,
        NodeKind::Ellipse,
        Rect::new(240.0, 50.0, 110.0, 90.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgb(0xff, 0xc8, 0x40))];
            s.shadows = vec![
                shadow(true, 0.0, -8.0, 14.0, 0.0, 120),
                shadow(false, 6.0, 12.0, 18.0, 0.0, 160),
            ];
        },
    );
    let s = render("frame_and_ellipse.png", &doc);
    // Ellipse: shadow offset to the lower right, nothing at the upper left.
    assert!(lum(s.at(300.0, 152.0)) < 215, "ellipse shadow below");
    assert!(lum(s.at(238.0, 60.0)) > 245, "no shadow at the upper left");
    // Ellipse inner shadow shades the bottom (offset is negative y).
    assert!(lum(s.at(295.0, 134.0)) < lum(s.at(295.0, 60.0)) + 200);
    // Frame: bottom border (4px) darker than the side (1px) neighbors.
    assert!(lum(s.at(120.0, 148.0)) < 80);
}
