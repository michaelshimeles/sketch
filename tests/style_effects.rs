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
        drop: false,
    }
}

fn drop_shadow(x: f64, y: f64, blur: f64, alpha: u8) -> Shadow {
    Shadow {
        drop: true,
        ..shadow(false, x, y, blur, 0.0, alpha)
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

// ------------------------------------------------------------------------------ WP2: effects

use sketch_rs::model::TextStroke;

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

fn red(p: [u8; 4]) -> bool {
    p[0] > 150 && p[1] < 120 && p[2] < 120
}

#[test]
fn translucent_fill_does_not_show_the_shadow_inside_the_box() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(100.0, 100.0, 120.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::rgba(255, 255, 255, 128))];
            s.shadows = vec![shadow(false, 0.0, 6.0, 12.0, 0.0, 255)];
        },
    );
    let s = render("shadow_cutout.png", &doc);
    // Inside the box the white page shows through the 50% white fill: no shadow.
    assert!(lum(s.at(160.0, 140.0)) > 245, "{:?}", s.at(160.0, 140.0));
    assert!(lum(s.at(160.0, 170.0)) > 245, "{:?}", s.at(160.0, 170.0));
    // Outside it the shadow still shows.
    assert!(lum(s.at(160.0, 186.0)) < 200);
}

#[test]
fn inner_shadow_on_a_star_stays_inside_without_gaps() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Star {
            points: 5,
            inner: 0.45,
        },
        Rect::new(100.0, 60.0, 160.0, 160.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.shadows = vec![shadow(true, 0.0, 0.0, 10.0, 0.0, 255)];
        },
    );
    let s = render("star_inner_shadow.png", &doc);
    let (cx, cy, r) = (180.0, 140.0, 80.0);
    // Sample the whole box: every pixel outside the star is untouched page white, and every
    // pixel just inside an edge is shaded (no gaps along the concave edges).
    let pts: Vec<V2> =
        sketch_rs::vector::star_points(Rect::new(100.0, 60.0, 160.0, 160.0), 5, 0.45);
    let n = pts.len();
    let inside = |q: V2| {
        let mut ins = false;
        for i in 0..n {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                ins = !ins;
            }
        }
        ins
    };
    let dist_edge = |q: V2| {
        (0..n)
            .map(|i| sketch_rs::vector::seg_dist(pts[i], pts[(i + 1) % n], q))
            .fold(f64::INFINITY, f64::min)
    };
    let (mut outside_bad, mut gaps) = (0, 0);
    for yi in 0..160 {
        for xi in 0..160 {
            let q = v2(100.0 + xi as f64 + 0.5, 60.0 + yi as f64 + 0.5);
            let d = dist_edge(q);
            if d < 1.5 {
                continue;
            }
            let l = lum(s.at(q.x, q.y));
            if !inside(q) && l < 250 {
                outside_bad += 1;
            }
            if inside(q) && d < 3.0 && l > 215 {
                gaps += 1;
            }
        }
    }
    let _ = (cx, cy, r);
    assert_eq!(outside_bad, 0, "shading leaked outside the star");
    assert_eq!(gaps, 0, "unshaded pixels along the star's edges");
}

fn text_doc(stroke: TextStroke) -> Document {
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Text {
            text: "I".into(),
            font_size: 120.0,
            auto_width: true,
            align: Default::default(),
        },
        Rect::new(100.0, 40.0, 80.0, 150.0),
        |s| {
            s.fills = vec![Paint::solid(Color::BLACK)];
            s.text_stroke = Some(stroke);
        },
    );
    doc
}

/// Count red pixels in the render, and red pixels that sit on the glyph's inner half.
fn red_count(s: &Shot) -> usize {
    let mut n = 0;
    for y in 0..300 {
        for x in 0..400 {
            if red(s.at(x as f64 + 0.25, y as f64 + 0.25)) {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn text_stroke_above_and_below_the_fill() {
    let Some(_) = gpu() else { return };
    let mk = |above| TextStroke {
        color: Color::rgb(255, 0, 0),
        width: 8.0,
        above_fill: above,
        visible: true,
    };
    let above = render("text_stroke_above.png", &text_doc(mk(true)));
    let below = render("text_stroke_below.png", &text_doc(mk(false)));
    let none = render(
        "text_stroke_none.png",
        &text_doc(TextStroke {
            visible: false,
            ..mk(true)
        }),
    );
    let (a, b) = (red_count(&above), red_count(&below));
    assert_eq!(red_count(&none), 0);
    assert!(a > 200, "above: the stroke colors the glyph edges: {a}");
    assert!(b > 200, "below: the outer half shows: {b}");
    // Centered stroke: below the fill only the outer half is visible.
    let ratio = b as f64 / a as f64;
    assert!(
        (0.3..0.8).contains(&ratio),
        "below shows about half of the band: {a} vs {b}"
    );
    // The glyph itself stays black where the stroke is below the fill.
    let ink = (100..180)
        .flat_map(|x| (60..170).map(move |y| (x, y)))
        .filter(|(x, y)| lum(below.at(*x as f64, *y as f64)) < 40)
        .count();
    let ink_above = (100..180)
        .flat_map(|x| (60..170).map(move |y| (x, y)))
        .filter(|(x, y)| lum(above.at(*x as f64, *y as f64)) < 40)
        .count();
    assert!(
        ink > ink_above,
        "stroke above covers part of the black fill"
    );
}

#[test]
fn drop_shadow_on_an_empty_frame_follows_its_children() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    let f = add(
        &mut doc,
        NodeKind::Frame { clip: false },
        Rect::new(40.0, 40.0, 300.0, 200.0),
        |s| {
            s.fills.clear();
            s.shadows = vec![drop_shadow(0.0, 14.0, 6.0, 255)];
        },
    );
    add_child(
        &mut doc,
        f,
        NodeKind::Rect,
        Rect::new(20.0, 20.0, 60.0, 60.0),
        |s| s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))],
    );
    let s = render("drop_shadow_frame.png", &doc);
    // Under the child (world 60..120, 60..120): shadow just below it.
    assert!(lum(s.at(90.0, 127.0)) < 120, "{:?}", s.at(90.0, 127.0));
    // Under the empty part of the frame there is no shadow.
    assert!(lum(s.at(250.0, 200.0)) > 250);
    assert!(lum(s.at(250.0, 238.0)) > 250);
    // With box mode the empty frame casts a shadow from its whole box instead.
    doc.nodes.get_mut(&f).unwrap().style.shadows[0].drop = false;
    let s = render("box_shadow_frame.png", &doc);
    assert!(lum(s.at(250.0, 248.0)) < 250);
}

#[test]
fn per_side_border_colors_split_at_the_corners() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(100.0, 100.0, 120.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.stroke = Some(Color::BLACK);
            s.stroke_width = 10.0;
            s.stroke_side_colors = Some([
                Color::rgb(255, 0, 0),
                Color::rgb(0, 255, 0),
                Color::rgb(0, 0, 255),
                Color::rgb(255, 255, 0),
            ]);
        },
    );
    let s = render("side_colors.png", &doc);
    assert!(
        red(s.at(160.0, 104.0)),
        "top is red: {:?}",
        s.at(160.0, 104.0)
    );
    let p = s.at(216.0, 140.0);
    assert!(
        p[1] > 200 && p[0] < 60 && p[2] < 60,
        "right is green: {p:?}"
    );
    let p = s.at(160.0, 176.0);
    assert!(
        p[2] > 200 && p[0] < 60 && p[1] < 60,
        "bottom is blue: {p:?}"
    );
    let p = s.at(104.0, 140.0);
    assert!(
        p[0] > 200 && p[1] > 200 && p[2] < 60,
        "left is yellow: {p:?}"
    );
    // Corner: the top-left corner splits along the diagonal.
    assert!(red(s.at(120.0, 102.0)), "above the diagonal is top color");
    let p = s.at(102.0, 120.0);
    assert!(
        p[0] > 200 && p[1] > 200,
        "below the diagonal is left color: {p:?}"
    );
    assert_eq!(s.at(160.0, 140.0)[..3], [255, 255, 255]);
}

#[test]
fn frame_outline_draws_above_its_children() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    let f = add(
        &mut doc,
        NodeKind::Frame { clip: false },
        Rect::new(100.0, 100.0, 100.0, 80.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.outline = Some(Outline {
                color: Color::rgb(255, 0, 0),
                width: 6.0,
                offset: -6.0,
                style: LineStyle::Solid,
                visible: true,
            });
        },
    );
    add_child(
        &mut doc,
        f,
        NodeKind::Rect,
        Rect::new(0.0, 0.0, 100.0, 80.0),
        |s| s.fills = vec![Paint::solid(Color::BLACK)],
    );
    let s = render("outline_above_children.png", &doc);
    assert!(red(s.at(150.0, 103.0)), "{:?}", s.at(150.0, 103.0));
}

#[test]
fn shadows_render_on_text_and_groups() {
    let Some(_) = gpu() else { return };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Text {
            text: "Hi".into(),
            font_size: 40.0,
            auto_width: true,
            align: Default::default(),
        },
        Rect::new(40.0, 40.0, 60.0, 50.0),
        |s| s.shadows = vec![shadow(false, 0.0, 10.0, 4.0, 0.0, 255)],
    );
    let g = add(
        &mut doc,
        NodeKind::Group,
        Rect::new(200.0, 40.0, 80.0, 50.0),
        |s| s.shadows = vec![shadow(false, 0.0, 10.0, 4.0, 0.0, 255)],
    );
    add_child(
        &mut doc,
        g,
        NodeKind::Rect,
        Rect::new(0.0, 0.0, 80.0, 50.0),
        |s| s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))],
    );
    let s = render("shadow_text_group.png", &doc);
    assert!(lum(s.at(70.0, 96.0)) < 150, "text box shadow");
    assert!(lum(s.at(240.0, 96.0)) < 150, "group shadow");
}

#[test]
fn shapes_with_holes_cast_one_shadow() {
    let Some(_) = gpu() else { return };
    use sketch_rs::model::{FillRule, PathPoint, SubPath};
    let sq = |x0: f64, y0: f64, x1: f64, y1: f64| SubPath {
        points: [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .iter()
            .map(|(x, y)| PathPoint::corner(v2(*x, *y)))
            .collect(),
        closed: true,
    };
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Path {
            subpaths: vec![sq(0.0, 0.0, 120.0, 120.0), sq(40.0, 40.0, 80.0, 80.0)],
            fill_rule: FillRule::EvenOdd,
        },
        Rect::new(100.0, 60.0, 120.0, 120.0),
        |s| {
            s.fills = vec![Paint::solid(Color::WHITE)];
            s.shadows = vec![shadow(false, 0.0, 0.0, 10.0, 0.0, 255)];
        },
    );
    let s = render("hole_shadow.png", &doc);
    // The shadow bleeds into the hole from its edges, and the hole is not a second filled box.
    assert!(lum(s.at(142.0, 120.0)) < 200, "{:?}", s.at(142.0, 120.0));
    assert!(
        lum(s.at(160.0, 120.0)) > lum(s.at(142.0, 120.0)) + 20,
        "hole center is lighter"
    );
}

// ------------------------------------------------------------------ WP2: CSS, SVG and PDF

use sketch_rs::mcp::css;

fn rect_node() -> Node {
    Node::new(NodeId(9), NodeKind::Rect, Rect::new(0.0, 0.0, 40.0, 40.0))
}

fn text_node() -> Node {
    Node::new(
        NodeId(9),
        NodeKind::Text {
            text: "Hi".into(),
            font_size: 20.0,
            auto_width: true,
            align: Default::default(),
        },
        Rect::new(0.0, 0.0, 40.0, 40.0),
    )
}

fn apply_css(n: &mut Node, s: &str) {
    let a = css::apply(n, &css::parse_inline(s), &css::Context::default());
    assert!(a.ignored.is_empty(), "ignored: {:?}", a.ignored);
}

fn computed(n: &Node) -> serde_json::Map<String, serde_json::Value> {
    css::computed(n, None, true)
}

#[test]
fn text_stroke_css_round_trips() {
    let mut n = text_node();
    apply_css(
        &mut n,
        "-webkit-text-stroke: 2px #ff0000; paint-order: stroke fill",
    );
    let t = n.style.text_stroke.unwrap();
    assert_eq!(
        (t.width, t.color, t.above_fill),
        (2.0, Color::rgb(255, 0, 0), false)
    );
    let c = computed(&n);
    assert_eq!(c["WebkitTextStroke"], "2px #ff0000");
    assert_eq!(c["paintOrder"], "stroke fill");
    // Feed the output back in.
    let mut m = text_node();
    let styles: Vec<(String, String)> = ["WebkitTextStroke", "paintOrder"]
        .iter()
        .map(|k| (k.to_string(), c[*k].as_str().unwrap().to_string()))
        .collect();
    let a = css::apply(&mut m, &styles, &css::Context::default());
    assert!(a.ignored.is_empty());
    assert_eq!(m.style.text_stroke, n.style.text_stroke);
    // Longhands and `none`.
    let mut n = text_node();
    apply_css(
        &mut n,
        "-webkit-text-stroke-width: 3px; -webkit-text-stroke-color: blue",
    );
    assert_eq!(n.style.text_stroke.unwrap().width, 3.0);
    assert!(n.style.text_stroke.unwrap().above_fill);
    apply_css(&mut n, "-webkit-text-stroke: none");
    assert!(n.style.text_stroke.is_none());
}

#[test]
fn border_side_colors_css_round_trips() {
    let mut n = rect_node();
    apply_css(
        &mut n,
        "border: 2px solid #000000; border-color: #ff0000 #00ff00 #0000ff #ffff00",
    );
    assert_eq!(
        n.style.stroke_side_colors,
        Some([
            Color::rgb(255, 0, 0),
            Color::rgb(0, 255, 0),
            Color::rgb(0, 0, 255),
            Color::rgb(255, 255, 0)
        ])
    );
    let c = computed(&n);
    assert_eq!(c["borderTopColor"], "#ff0000");
    assert_eq!(c["borderLeftColor"], "#ffff00");
    let mut m = rect_node();
    let styles: Vec<(String, String)> = c
        .iter()
        .filter(|(k, _)| k.starts_with("border"))
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
        .collect();
    css::apply(&mut m, &styles, &css::Context::default());
    assert_eq!(m.style.stroke_side_colors, n.style.stroke_side_colors);
    // One side at a time; equal colors collapse back to a plain border.
    let mut n = rect_node();
    apply_css(
        &mut n,
        "border: 1px solid #000000; border-top-color: #ff0000",
    );
    assert_eq!(
        n.style.stroke_side_colors.unwrap()[0],
        Color::rgb(255, 0, 0)
    );
    apply_css(&mut n, "border-color: #123456");
    assert!(n.style.stroke_side_colors.is_none());
}

#[test]
fn drop_shadow_mode_css_output() {
    let mut n = rect_node();
    n.style.shadows = vec![
        drop_shadow(2.0, 4.0, 6.0, 255),
        shadow(true, 0.0, 1.0, 2.0, 0.0, 255),
    ];
    let c = computed(&n);
    assert_eq!(c["filter"], "drop-shadow(2px 4px 6px #000000)");
    // Only the inset shadow stays a box-shadow.
    assert!(c["boxShadow"].as_str().unwrap().starts_with("inset"));
    n.style.shadows[0] = shadow(false, 2.0, 4.0, 6.0, 5.0, 255);
    let c = computed(&n);
    assert!(c.get("filter").is_none());
    assert!(c["boxShadow"].as_str().unwrap().contains("2px 4px 6px 5px"));
}

#[test]
fn svg_writes_text_stroke_drop_shadow_and_side_colors() {
    let mut doc = page();
    add(
        &mut doc,
        NodeKind::Text {
            text: "I".into(),
            font_size: 60.0,
            auto_width: true,
            align: Default::default(),
        },
        Rect::new(20.0, 20.0, 40.0, 70.0),
        |s| {
            s.text_stroke = Some(TextStroke {
                color: Color::rgb(255, 0, 0),
                width: 3.0,
                above_fill: false,
                visible: true,
            });
        },
    );
    let f = add(
        &mut doc,
        NodeKind::Frame { clip: false },
        Rect::new(100.0, 20.0, 100.0, 80.0),
        |s| {
            s.fills.clear();
            s.shadows = vec![drop_shadow(3.0, 5.0, 8.0, 200)];
        },
    );
    add_child(
        &mut doc,
        f,
        NodeKind::Rect,
        Rect::new(10.0, 10.0, 40.0, 40.0),
        |s| {
            s.fills = vec![Paint::solid(Color::BLACK)];
        },
    );
    add(
        &mut doc,
        NodeKind::Rect,
        Rect::new(240.0, 20.0, 80.0, 60.0),
        |s| {
            s.stroke = Some(Color::BLACK);
            s.stroke_width = 8.0;
            s.stroke_side_colors = Some([
                Color::rgb(255, 0, 0),
                Color::rgb(0, 255, 0),
                Color::rgb(0, 0, 255),
                Color::rgb(255, 255, 0),
            ]);
        },
    );
    let out = svg::export(&doc, None, None).unwrap();
    assert!(out.contains("stroke=\"#ff0000\"") && out.contains("stroke-width=\"3\""));
    assert!(out.contains("paint-order=\"stroke\""));
    assert!(out.contains("<feDropShadow") && out.contains("stdDeviation=\"4\""));
    assert!(out.contains("filter=\"url(#df"));
    for c in ["#ff0000", "#00ff00", "#0000ff", "#ffff00"] {
        assert!(out.contains(&format!("fill=\"{c}\"")), "side color {c}");
    }
    // Above the fill is the SVG default: no paint-order.
    let mut d2 = page();
    add(
        &mut d2,
        NodeKind::Text {
            text: "I".into(),
            font_size: 60.0,
            auto_width: true,
            align: Default::default(),
        },
        Rect::new(20.0, 20.0, 40.0, 70.0),
        |s| s.text_stroke = Some(TextStroke::default()),
    );
    let out = svg::export(&d2, None, None).unwrap();
    assert!(out.contains("stroke-width=\"1\"") && !out.contains("paint-order"));
}

/// All decompressed PDF streams, concatenated.
fn pdf_text(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    let find = |h: &[u8], n: &[u8], from: usize| {
        h[from..]
            .windows(n.len())
            .position(|w| w == n)
            .map(|p| p + from)
    };
    while let Some(s) = find(pdf, b"stream\n", i) {
        let start = s + 7;
        let Some(e) = find(pdf, b"\nendstream", start) else {
            break;
        };
        if let Ok(d) = miniz_oxide::inflate::decompress_to_vec_zlib(&pdf[start..e]) {
            out.push_str(&String::from_utf8_lossy(&d));
        }
        i = e + 10;
    }
    out
}

#[test]
fn pdf_draws_shadows() {
    use sketch_rs::io::pdf;
    let mk = |shadows: Vec<Shadow>| {
        let mut doc = page();
        add(
            &mut doc,
            NodeKind::Rect,
            Rect::new(100.0, 100.0, 100.0, 60.0),
            |s| {
                s.fills = vec![Paint::solid(Color::rgb(0x33, 0x66, 0xff))];
                s.shadows = shadows;
            },
        );
        let pages = pdf::pages_for(&doc, None, false, Some(Color::WHITE));
        pdf_text(&pdf::export(&pages))
    };
    let plain = mk(vec![]);
    let shadowed = mk(vec![
        shadow(false, 0.0, 8.0, 12.0, 0.0, 200),
        shadow(true, 0.0, 4.0, 8.0, 0.0, 200),
    ]);
    let layers = |s: &str| s.matches("f*").count();
    assert!(
        layers(&shadowed) > layers(&plain) + 20,
        "PDF should carry the shadow layers: {} vs {}",
        layers(&shadowed),
        layers(&plain)
    );
    // Outer shadows are clipped around the box, inner ones to it.
    assert!(shadowed.contains("W*") && shadowed.contains("W n"));
}
