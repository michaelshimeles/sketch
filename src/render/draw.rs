//! Nodes → backend-neutral vector draw operations in world coordinates.
//!
//! The GPU tessellator, the SVG writer and the PDF writer all consume these ops, so every
//! backend draws the same geometry: shape outlines, gradients, images, strokes and glyphs.

use crate::assets;
use crate::geom::{Rect, V2, v2};
use crate::ink;
use crate::model::{
    BlendMode, Cap, Color, Document, FillRule, ImageMode, Join, LineStyle, Node, NodeId, NodeKind,
    Paint, Stop, StrokeAlign, TextStroke,
};
use crate::text::{self, FaceId};
use crate::vector::{self, VPath};
use i_overlay::core::fill_rule::FillRule as OvFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;

#[derive(Debug, Clone, PartialEq)]
pub enum PaintSpec {
    /// Straight-alpha RGBA, opacity already applied.
    Solid([f32; 4]),
    Linear {
        p0: V2,
        p1: V2,
        stops: Vec<Stop>,
        opacity: f32,
    },
    /// Ellipse with center and the two radius vectors.
    Radial {
        center: V2,
        rx: V2,
        ry: V2,
        stops: Vec<Stop>,
        opacity: f32,
    },
    Image {
        asset: String,
        /// World rect of one copy of the image.
        place: Rect,
        tile: bool,
        opacity: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrawOp {
    Fill {
        path: VPath,
        paint: PaintSpec,
        even_odd: bool,
    },
    Stroke {
        path: VPath,
        color: [f32; 4],
        width: f64,
        cap: Cap,
        join: Join,
        dash: Vec<f64>,
    },
    /// Glyphs sharing one face, size and color; positions are world baselines.
    Glyphs {
        face: FaceId,
        size: f64,
        color: [f32; 4],
        glyphs: Vec<(u16, V2)>,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NodeDraw {
    pub ops: Vec<DrawOp>,
    pub blend: BlendMode,
    /// Ops before this index are fills; inner shadows draw between them and the rest.
    pub fills_end: usize,
}

pub fn rgba(c: Color, opacity: f64) -> [f32; 4] {
    c.to_f32(opacity)
}

/// The node's outline in world space (None for text and groups).
pub fn shape_path(n: &Node, wr: Rect) -> Option<VPath> {
    Some(match &n.kind {
        NodeKind::Frame { .. } | NodeKind::Rect => vector::rounded_rect(wr, n.style.corner_radii()),
        NodeKind::Ellipse => vector::ellipse(wr),
        NodeKind::Polygon { sides } => {
            vector::rounded_polygon(&vector::polygon_points(wr, *sides), n.style.corner_radius)
        }
        NodeKind::Star { points, inner } => vector::rounded_polygon(
            &vector::star_points(wr, *points, *inner),
            n.style.corner_radius,
        ),
        NodeKind::Path { subpaths, .. } => vector::from_subpaths(wr.min(), subpaths),
        NodeKind::Line { a, b } => VPath::polyline(&[wr.min() + *a, wr.min() + *b], false),
        NodeKind::Stroke {
            points,
            width,
            thinning,
        } => {
            let o = ink::outline(points, *width, *thinning);
            let pts: Vec<V2> = o.iter().map(|q| wr.min() + *q).collect();
            VPath::polyline(&pts, true)
        }
        NodeKind::Connector { points, route, .. } => {
            let pts: Vec<V2> = points.iter().map(|p| wr.min() + *p).collect();
            crate::connector::line_path(&pts, *route)
        }
        NodeKind::Sticky { .. } => vector::rounded_rect(wr, [n.style.corner_radius.max(2.0); 4]),
        NodeKind::Text { .. } | NodeKind::Group => return None,
    })
}

/// The outline shadows are cast from: the node's shape, or its box for text and groups.
pub fn shadow_path(n: &Node, wr: Rect) -> Option<VPath> {
    shape_path(n, wr).or_else(|| Some(vector::rounded_rect(wr, n.style.corner_radii())))
}

/// The visible text stroke of a text or sticky node.
pub fn text_stroke(n: &Node) -> Option<TextStroke> {
    n.style
        .text_stroke
        .filter(|t| t.visible && t.width > 0.0 && t.color.a > 0)
        .filter(|_| n.kind.text().is_some())
}

/// Whether a frame's outline paints after its children (it is the topmost thing on the frame).
pub fn outline_after_children(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Frame { .. }) && !n.children.is_empty()
}

/// A frame's outline ops, for drawing above its children.
pub fn outline_draw(n: &Node, wr: Rect, opacity: f64) -> Vec<DrawOp> {
    let mut ops = Vec::new();
    outline_ops(n, wr, opacity, &mut ops);
    ops
}

/// Whether the outline is a closed area (fills apply).
pub fn is_area(n: &Node) -> bool {
    !matches!(
        n.kind,
        NodeKind::Line { .. }
            | NodeKind::Text { .. }
            | NodeKind::Group
            | NodeKind::Connector { .. }
    ) && !matches!(&n.kind, NodeKind::Path { subpaths, .. } if subpaths.iter().all(|s| !s.closed))
}

/// Stroke outline honoring inside/outside alignment for box shapes.
fn stroke_path(n: &Node, wr: Rect) -> Option<VPath> {
    let d = match n.style.stroke_align {
        StrokeAlign::Center => 0.0,
        StrokeAlign::Inside => -n.style.stroke_width * 0.5,
        StrokeAlign::Outside => n.style.stroke_width * 0.5,
    };
    if !matches!(
        n.kind,
        NodeKind::Frame { .. }
            | NodeKind::Rect
            | NodeKind::Ellipse
            | NodeKind::Polygon { .. }
            | NodeKind::Star { .. }
    ) {
        return shape_path(n, wr);
    }
    offset_shape(n, wr, d)
}

/// Where one copy of an image goes for a given mode.
pub fn image_place(mode: ImageMode, wr: Rect, iw: f64, ih: f64) -> Rect {
    let (iw, ih) = (iw.max(1.0), ih.max(1.0));
    match mode {
        ImageMode::Stretch => wr,
        ImageMode::Tile => Rect::new(wr.x, wr.y, iw, ih),
        ImageMode::Fill | ImageMode::Fit => {
            let s = if mode == ImageMode::Fill {
                (wr.w / iw).max(wr.h / ih)
            } else {
                (wr.w / iw).min(wr.h / ih)
            };
            let size = v2(iw * s, ih * s);
            let c = wr.center();
            Rect::new(c.x - size.x * 0.5, c.y - size.y * 0.5, size.x, size.y)
        }
    }
}

pub fn paint_spec(p: &Paint, wr: Rect, opacity: f64) -> Option<PaintSpec> {
    let at = |u: V2| v2(wr.x + u.x * wr.w, wr.y + u.y * wr.h);
    Some(match p {
        Paint::Solid { color } => PaintSpec::Solid(rgba(*color, opacity)),
        Paint::Linear { stops, from, to } => PaintSpec::Linear {
            p0: at(*from),
            p1: at(*to),
            stops: sorted(stops),
            opacity: opacity as f32,
        },
        Paint::Radial {
            stops,
            center,
            radius,
        } => PaintSpec::Radial {
            center: at(*center),
            rx: v2(radius.x * wr.w, 0.0),
            ry: v2(0.0, radius.y * wr.h),
            stops: sorted(stops),
            opacity: opacity as f32,
        },
        Paint::Image {
            asset,
            mode,
            opacity: o,
        } => {
            let a = assets::get(asset);
            let (iw, ih) = a
                .as_ref()
                .map_or((wr.w, wr.h), |a| (a.width as f64, a.height as f64));
            if a.is_none() {
                // Missing asset: a neutral placeholder.
                return Some(PaintSpec::Solid(rgba(
                    Color::rgb(0xcc, 0xcc, 0xd2),
                    opacity * o,
                )));
            }
            PaintSpec::Image {
                asset: asset.clone(),
                place: image_place(*mode, wr, iw, ih),
                tile: *mode == ImageMode::Tile,
                opacity: (opacity * o) as f32,
            }
        }
    })
}

fn sorted(stops: &[Stop]) -> Vec<Stop> {
    let mut s = stops.to_vec();
    s.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    s
}

/// Draw ops for one node (not its children), in world space.
pub fn node_draw(n: &Node, wr: Rect, opacity: f64) -> NodeDraw {
    node_draw_with(n, wr, opacity, true)
}

/// Like `node_draw`; `text_stroke` says whether a text stroke becomes stroke ops (the SVG
/// writer sets it to false and writes the stroke on the glyph paths instead).
pub fn node_draw_with(n: &Node, wr: Rect, opacity: f64, text_stroke: bool) -> NodeDraw {
    let mut ops = Vec::new();
    if let Some(r) = n.style.rough {
        ops = super::rough::node_ops(n, wr, opacity, &r);
        return NodeDraw {
            fills_end: ops.len(),
            ops,
            blend: n.style.blend,
        };
    }
    let mut fills_end = None;
    match &n.kind {
        NodeKind::Group => {}
        NodeKind::Text { .. } => {
            // An inset shadow sits under the text.
            fills_end = Some(0);
            text_ops(n, wr, opacity, &mut ops, text_stroke);
        }
        NodeKind::Connector { .. } => connector_ops(n, wr, opacity, &mut ops, false),
        NodeKind::Sticky { .. } => {
            let c = n
                .style
                .fills
                .last()
                .map_or(Color::rgb(0xff, 0xdf, 0x6b), |p| p.preview_color());
            let rad = [n.style.corner_radius.max(2.0); 4];
            // Soft drop shadow, then the note and its text.
            for (i, a) in [(3.0, 0.05), (1.5, 0.07)] {
                ops.push(DrawOp::Fill {
                    path: vector::rounded_rect(wr.translate(v2(0.0, i)).inflate(i * 0.5), rad),
                    paint: PaintSpec::Solid(rgba(Color::rgba(0, 0, 0, (a * 255.0) as u8), opacity)),
                    even_odd: false,
                });
            }
            ops.push(DrawOp::Fill {
                path: vector::rounded_rect(wr, rad),
                paint: PaintSpec::Solid(rgba(c, opacity)),
                even_odd: false,
            });
            fills_end = Some(ops.len());
            if let Some(sc) = n.style.stroke
                && n.style.stroke_width > 0.0
            {
                ops.push(DrawOp::Stroke {
                    path: vector::rounded_rect(wr, rad),
                    color: rgba(sc, opacity),
                    width: n.style.stroke_width,
                    cap: n.style.cap,
                    join: n.style.join,
                    dash: n.style.dash.clone(),
                });
            }
            text_ops(n, wr, opacity, &mut ops, text_stroke);
        }
        NodeKind::Line { .. } => {
            if let (Some(c), Some(path)) = (n.style.stroke, shape_path(n, wr)) {
                ops.push(DrawOp::Stroke {
                    path,
                    color: rgba(c, opacity),
                    width: n.style.stroke_width.max(0.0),
                    cap: if n.style.cap == Cap::Butt {
                        Cap::Round
                    } else {
                        n.style.cap
                    },
                    join: n.style.join,
                    dash: n.style.dash.clone(),
                });
            }
        }
        NodeKind::Stroke { .. } => {
            let c = n
                .style
                .fills
                .last()
                .map_or(Color::INK, |p| p.preview_color());
            if let Some(path) = shape_path(n, wr) {
                ops.push(DrawOp::Fill {
                    path,
                    paint: PaintSpec::Solid(rgba(c, opacity)),
                    even_odd: false,
                });
            }
        }
        _ => {
            let Some(path) = shape_path(n, wr) else {
                return NodeDraw::default();
            };
            let even_odd = matches!(
                n.kind,
                NodeKind::Path {
                    fill_rule: FillRule::EvenOdd,
                    ..
                }
            );
            if is_area(n) {
                for p in &n.style.fills {
                    if let Some(paint) = paint_spec(p, wr, opacity) {
                        ops.push(DrawOp::Fill {
                            path: path.clone(),
                            paint,
                            even_odd,
                        });
                    }
                }
            }
            fills_end = Some(ops.len());
            let sides = n.style.stroke_sides.filter(|_| is_box(n));
            let side_colors = n.style.stroke_side_colors.filter(|_| is_box(n));
            if sides.is_some() || side_colors.is_some_and(|c| c.iter().any(|x| x.a > 0)) {
                let base = n.style.stroke.map_or([0.0; 4], |c| rgba(c, opacity));
                let colors = side_colors.map_or([base; 4], |c| c.map(|x| rgba(x, opacity)));
                let widths = sides.unwrap_or([n.style.stroke_width.max(0.0); 4]);
                if n.style.stroke.is_some() || side_colors.is_some() {
                    side_border_ops(n, wr, colors, widths, &mut ops);
                }
            } else if let Some(c) = n.style.stroke
                && n.style.stroke_width > 0.0
                && let Some(sp) = stroke_path(n, wr)
            {
                ops.push(DrawOp::Stroke {
                    path: sp,
                    color: rgba(c, opacity),
                    width: n.style.stroke_width,
                    cap: n.style.cap,
                    join: n.style.join,
                    dash: n.style.dash.clone(),
                });
            }
            if !outline_after_children(n) {
                outline_ops(n, wr, opacity, &mut ops);
            }
        }
    }
    NodeDraw {
        fills_end: fills_end.unwrap_or(ops.len()),
        ops,
        blend: n.style.blend,
    }
}

fn is_box(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Frame { .. } | NodeKind::Rect)
}

/// The outline of the node's shape grown by `d` (shrunk when negative), with box corner radii
/// growing by `d` like CSS. None when the shape vanishes.
pub fn offset_shape(n: &Node, wr: Rect, d: f64) -> Option<VPath> {
    if d == 0.0 {
        return shape_path(n, wr);
    }
    let r = wr.inflate(d);
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    match &n.kind {
        NodeKind::Frame { .. } | NodeKind::Rect => Some(vector::rounded_rect(
            r,
            n.style
                .corner_radii()
                .map(|x| if x > 0.0 { (x + d).max(0.0) } else { 0.0 }),
        )),
        NodeKind::Ellipse => Some(vector::ellipse(r)),
        NodeKind::Polygon { sides } => Some(vector::rounded_polygon(
            &vector::polygon_points(r, *sides),
            n.style.corner_radius,
        )),
        NodeKind::Star { points, inner } => Some(vector::rounded_polygon(
            &vector::star_points(r, *points, *inner),
            n.style.corner_radius,
        )),
        _ => {
            let path = shape_path(n, wr)?;
            let mut out = VPath::new();
            for poly in path.flatten(0.1) {
                if poly.closed
                    && let Some(pts) = super::effects::offset_polygon(&poly.pts, d)
                {
                    out.append(&VPath::polyline(&pts, true));
                }
            }
            (!out.is_empty()).then_some(out)
        }
    }
}

/// CSS `outline`: a line drawn outside the box edge, `offset` away from it.
fn outline_ops(n: &Node, wr: Rect, opacity: f64, ops: &mut Vec<DrawOp>) {
    let Some(o) = n.style.outline.filter(|o| o.visible && o.width > 0.0) else {
        return;
    };
    if !is_area(n) || matches!(n.kind, NodeKind::Sticky { .. }) {
        return;
    }
    let Some(path) = offset_shape(n, wr, o.offset + o.width * 0.5) else {
        return;
    };
    let (dash, cap) = match o.style {
        LineStyle::Solid => (Vec::new(), Cap::Butt),
        LineStyle::Dashed => (vec![o.width * 3.0, o.width * 2.0], Cap::Butt),
        LineStyle::Dotted => (vec![0.001, o.width * 2.0], Cap::Round),
    };
    ops.push(DrawOp::Stroke {
        path,
        color: rgba(o.color, opacity),
        width: o.width,
        cap,
        join: Join::Miter,
        dash,
    });
}

/// Box border with a width and color per side (top, right, bottom, left), drawn inside the
/// box. Equal widths use a plain inside stroke (so dash and cap apply); different widths fill
/// the band between the outer edge and the padding edge, or stroke each side when dashed.
/// Different colors split the band along the corner diagonals, like CSS.
fn side_border_ops(
    n: &Node,
    wr: Rect,
    colors: [[f32; 4]; 4],
    sides: [f64; 4],
    ops: &mut Vec<DrawOp>,
) {
    let [t, r, b, l] = sides.map(|w| w.max(0.0));
    if t + r + b + l <= 0.0 || colors.iter().all(|c| c[3] <= 0.0) {
        return;
    }
    let radii = n.style.corner_radii();
    let st = &n.style;
    let same_color = colors.iter().all(|c| *c == colors[0]);
    let color = colors[0];
    if same_color && t == r && r == b && b == l {
        let half = t * 0.5;
        let inner = wr.inflate(-half);
        if inner.w > 0.0 && inner.h > 0.0 {
            ops.push(DrawOp::Stroke {
                path: vector::rounded_rect(inner, radii.map(|x| (x - half).max(0.0))),
                color,
                width: t,
                cap: st.cap,
                join: st.join,
                dash: st.dash.clone(),
            });
        } else {
            ops.push(DrawOp::Fill {
                path: vector::rounded_rect(wr, radii),
                paint: PaintSpec::Solid(color),
                even_odd: false,
            });
        }
        return;
    }
    if st.dash.iter().any(|d| *d > 0.0) {
        let (x0, y0, x1, y1) = (wr.x, wr.y, wr.right(), wr.bottom());
        let lines = [
            (t, v2(x0, y0 + t * 0.5), v2(x1, y0 + t * 0.5)),
            (r, v2(x1 - r * 0.5, y0), v2(x1 - r * 0.5, y1)),
            (b, v2(x1, y1 - b * 0.5), v2(x0, y1 - b * 0.5)),
            (l, v2(x0 + l * 0.5, y1), v2(x0 + l * 0.5, y0)),
        ];
        for ((w, a, c), color) in lines.into_iter().zip(colors) {
            if w <= 0.0 || color[3] <= 0.0 {
                continue;
            }
            ops.push(DrawOp::Stroke {
                path: VPath::polyline(&[a, c], false),
                color,
                width: w,
                cap: st.cap,
                join: st.join,
                dash: st.dash.clone(),
            });
        }
        return;
    }
    let mut path = vector::rounded_rect(wr, radii);
    let inner = Rect::new(wr.x + l, wr.y + t, wr.w - l - r, wr.h - t - b);
    let has_inner = inner.w > 0.0 && inner.h > 0.0;
    if has_inner {
        path.append(&padding_edge(wr, radii, [t, r, b, l], inner));
    }
    if same_color {
        ops.push(DrawOp::Fill {
            path,
            paint: PaintSpec::Solid(color),
            even_odd: true,
        });
        return;
    }
    // The band cut into four wedges along the lines from each outer corner through its inner
    // corner (stretched past it so the rounded inner corners stay covered).
    let ring: Vec<Vec<[f64; 2]>> = path
        .flatten(0.01)
        .into_iter()
        .filter(|p| p.pts.len() >= 3)
        .map(|p| p.pts.iter().map(|q| [q.x, q.y]).collect())
        .collect();
    let (x0, y0, x1, y1) = (wr.x, wr.y, wr.right(), wr.bottom());
    let outer = [v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)];
    let (ix0, iy0, ix1, iy1) = if has_inner {
        (inner.x, inner.y, inner.right(), inner.bottom())
    } else {
        (x0 + l, y0 + t, x1 - r, y1 - b)
    };
    let inn = [v2(ix0, iy0), v2(ix1, iy0), v2(ix1, iy1), v2(ix0, iy1)];
    let k = if has_inner { 1.5 } else { 1.0 };
    let far: Vec<V2> = (0..4).map(|i| outer[i] + (inn[i] - outer[i]) * k).collect();
    for side in 0..4 {
        let (a, bb) = (side, (side + 1) % 4);
        if sides[side] <= 0.0 || colors[side][3] <= 0.0 {
            continue;
        }
        let quad: Vec<[f64; 2]> = [outer[a], outer[bb], far[bb], far[a]]
            .iter()
            .map(|q| [q.x, q.y])
            .collect();
        let shapes = ring.overlay(&vec![quad], OverlayRule::Intersect, OvFill::EvenOdd);
        let mut p = VPath::new();
        for c in shapes.into_iter().flatten() {
            let pts: Vec<V2> = c.iter().map(|q| v2(q[0], q[1])).collect();
            p.append(&VPath::polyline(&pts, true));
        }
        if !p.is_empty() {
            ops.push(DrawOp::Fill {
                path: p,
                paint: PaintSpec::Solid(colors[side]),
                even_odd: true,
            });
        }
    }
}

/// The inner edge of a border: the padding box with elliptical corners
/// (outer radius minus the two adjacent border widths), like CSS.
fn padding_edge(wr: Rect, radii: [f64; 4], sides: [f64; 4], inner: Rect) -> VPath {
    let [t, r, b, l] = sides;
    let max = (wr.w.min(wr.h) * 0.5).max(0.0);
    let [tl, tr, br, bl] = radii.map(|x| x.clamp(0.0, max));
    // (rx, ry) per corner: tl, tr, br, bl.
    let mut c = [
        ((tl - l).max(0.0), (tl - t).max(0.0)),
        ((tr - r).max(0.0), (tr - t).max(0.0)),
        ((br - r).max(0.0), (br - b).max(0.0)),
        ((bl - l).max(0.0), (bl - b).max(0.0)),
    ];
    let fit = |a: f64, b: f64, room: f64| if a + b > room { room / (a + b) } else { 1.0 };
    let f = fit(c[0].0, c[1].0, inner.w)
        .min(fit(c[3].0, c[2].0, inner.w))
        .min(fit(c[0].1, c[3].1, inner.h))
        .min(fit(c[1].1, c[2].1, inner.h));
    for q in &mut c {
        q.0 *= f;
        q.1 *= f;
    }
    let k = 1.0 - vector::KAPPA;
    let (x0, y0, x1, y1) = (inner.x, inner.y, inner.right(), inner.bottom());
    let mut p = VPath::new();
    p.move_to(v2(x0 + c[0].0, y0));
    p.line_to(v2(x1 - c[1].0, y0));
    p.cubic_to(
        v2(x1 - c[1].0 * k, y0),
        v2(x1, y0 + c[1].1 * k),
        v2(x1, y0 + c[1].1),
    );
    p.line_to(v2(x1, y1 - c[2].1));
    p.cubic_to(
        v2(x1, y1 - c[2].1 * k),
        v2(x1 - c[2].0 * k, y1),
        v2(x1 - c[2].0, y1),
    );
    p.line_to(v2(x0 + c[3].0, y1));
    p.cubic_to(
        v2(x0 + c[3].0 * k, y1),
        v2(x0, y1 - c[3].1 * k),
        v2(x0, y1 - c[3].1),
    );
    p.line_to(v2(x0, y0 + c[0].1));
    p.cubic_to(
        v2(x0, y0 + c[0].1 * k),
        v2(x0 + c[0].0 * k, y0),
        v2(x0 + c[0].0, y0),
    );
    p.close();
    p
}

/// A connector's line and heads. With `rough`, only the heads are produced (the line comes
/// from the rough renderer).
pub fn connector_ops(n: &Node, wr: Rect, opacity: f64, ops: &mut Vec<DrawOp>, heads_only: bool) {
    let NodeKind::Connector {
        points,
        route,
        start_head,
        end_head,
        ..
    } = &n.kind
    else {
        return;
    };
    let Some(c) = n.style.stroke else { return };
    let color = rgba(c, opacity);
    let sw = n.style.stroke_width.max(0.5);
    let pts: Vec<V2> = points.iter().map(|p| wr.min() + *p).collect();
    if pts.len() < 2 {
        return;
    }
    if !heads_only {
        ops.push(DrawOp::Stroke {
            path: crate::connector::line_path(&pts, *route),
            color,
            width: sw,
            cap: Cap::Round,
            join: Join::Round,
            dash: n.style.dash.clone(),
        });
    }
    let last = pts.len() - 1;
    for (head, tip, from) in [
        (*start_head, pts[0], pts[1]),
        (*end_head, pts[last], pts[last - 1]),
    ] {
        let (lines, polys) = crate::connector::head_shapes(head, tip, from, sw, tip.dist(from));
        for l in lines {
            ops.push(DrawOp::Stroke {
                path: VPath::polyline(&l, false),
                color,
                width: sw,
                cap: Cap::Round,
                join: Join::Round,
                dash: Vec::new(),
            });
        }
        for p in polys {
            let path = VPath::polyline(&p, true);
            ops.push(DrawOp::Fill {
                path: path.clone(),
                paint: PaintSpec::Solid(color),
                even_odd: false,
            });
            ops.push(DrawOp::Stroke {
                path,
                color,
                width: sw,
                cap: Cap::Round,
                join: Join::Round,
                dash: Vec::new(),
            });
        }
    }
}

fn text_ops(n: &Node, wr: Rect, opacity: f64, ops: &mut Vec<DrawOp>, stroke: bool) {
    let Some(l) = text::layout_node(n) else {
        return;
    };
    let o = wr.min() + text::text_offset(n);
    let mut runs: Vec<DrawOp> = Vec::new();
    let mut outline = VPath::new();
    let stroke = text_stroke(n).filter(|_| stroke);
    let mut i = 0;
    while i < l.glyphs.len() {
        let g0 = l.glyphs[i];
        let mut glyphs = Vec::new();
        while i < l.glyphs.len() {
            let g = &l.glyphs[i];
            if g.face != g0.face || g.size != g0.size || g.color != g0.color {
                break;
            }
            glyphs.push((g.gid, o + v2(g.x, g.baseline)));
            i += 1;
        }
        if stroke.is_some() {
            for (gid, at) in &glyphs {
                outline.append(&text::glyph_path(g0.face, *gid, *at, g0.size));
            }
        }
        runs.push(DrawOp::Glyphs {
            face: g0.face,
            size: g0.size,
            color: rgba(g0.color, opacity),
            glyphs,
        });
    }
    // CSS strokes are centered on the outline: above the fill both halves show, below it
    // only the outer half does.
    let stroke_op = stroke
        .filter(|_| !outline.is_empty())
        .map(|ts| DrawOp::Stroke {
            path: outline,
            color: rgba(ts.color, opacity),
            width: ts.width,
            cap: Cap::Butt,
            join: Join::Miter,
            dash: Vec::new(),
        });
    let above = stroke.is_none_or(|ts| ts.above_fill);
    if !above {
        ops.extend(stroke_op.clone());
    }
    ops.extend(runs);
    if above {
        ops.extend(stroke_op);
    }
    // Underline / strikethrough as thin rectangles.
    for g in l.glyphs.iter().filter(|g| g.underline || g.strike) {
        let th = (g.size / 14.0).max(0.5);
        for (on, dy) in [(g.underline, g.size * 0.12), (g.strike, -g.size * 0.28)] {
            if on {
                let r = Rect::new(o.x + g.x, o.y + g.baseline + dy, g.advance, th);
                ops.push(DrawOp::Fill {
                    path: vector::rounded_rect(r, [0.0; 4]),
                    paint: PaintSpec::Solid(rgba(g.color, opacity)),
                    even_odd: false,
                });
            }
        }
    }
}

/// Product of ancestor opacities.
pub fn inherited_opacity(doc: &Document, id: NodeId) -> f64 {
    doc.ancestors(id)
        .iter()
        .filter_map(|a| doc.get(*a))
        .map(|n| n.style.opacity)
        .product()
}

/// World bounds a node draws into (rect plus stroke overhang).
pub fn draw_bounds(n: &Node, wr: Rect) -> Rect {
    let mut pad = match n.style.stroke_align {
        StrokeAlign::Inside => 0.0,
        StrokeAlign::Center => n.style.stroke_width * 0.5,
        StrokeAlign::Outside => n.style.stroke_width,
    };
    if n.style.stroke.is_none() && !matches!(n.kind, NodeKind::Line { .. }) {
        pad = 0.0;
    }
    if n.style.rough.is_some() {
        pad += n.style.stroke_width * 2.0 + 4.0;
    }
    if matches!(n.kind, NodeKind::Line { .. }) {
        pad = pad.max(n.style.stroke_width * 0.5);
    }
    if matches!(n.kind, NodeKind::Connector { .. }) {
        // Arrowheads reach past the end points.
        pad = pad.max(n.style.stroke_width + 20.0);
    }
    if matches!(n.kind, NodeKind::Sticky { .. }) {
        pad = pad.max(4.0);
    }
    let mut b = wr.inflate(pad);
    // Drop shadows chain: each is cast from the layer plus the ones before it.
    let (mut at, mut reach) = (v2(0.0, 0.0), 0.0);
    for sh in n.style.shadows.iter().filter(|s| s.visible && !s.inset) {
        if sh.drop {
            at = at + v2(sh.x, sh.y);
            reach += sh.blur.max(0.0);
            b = b.union(&wr.translate(at).inflate(reach));
        } else {
            let g = (sh.spread.max(0.0) + sh.blur.max(0.0)).max(0.0);
            b = b.union(&wr.translate(v2(sh.x, sh.y)).inflate(g));
        }
    }
    if is_area(n)
        && !matches!(n.kind, NodeKind::Sticky { .. })
        && let Some(o) = n.style.outline.filter(|o| o.visible && o.width > 0.0)
    {
        b = b.union(&wr.inflate((o.offset + o.width).max(0.0)));
    }
    if let Some(ts) = text_stroke(n) {
        b = b.inflate(ts.width);
    }
    b
}
