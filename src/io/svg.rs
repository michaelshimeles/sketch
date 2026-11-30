//! SVG export from the shared draw ops. Text is emitted as glyph outlines so the file renders
//! identically without fonts; images are embedded as data URLs.

use crate::assets;
use crate::geom::Rect;
use crate::model::{BlendMode, Color, Document, LineStyle, Node, NodeId, NodeKind, Outline, Stop};
use crate::render::draw::{self, DrawOp, PaintSpec};
use crate::text;
use crate::vector::{self, VPath};
use std::fmt::Write;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(crate) fn n(x: f64) -> String {
    let r = (x * 100.0).round() / 100.0;
    if r == 0.0 {
        "0".into()
    } else if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

fn hex(c: [f32; 4]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

fn color_attr(attr: &str, c: [f32; 4]) -> String {
    if c[3] >= 0.999 {
        format!(" {attr}=\"{}\"", hex(c))
    } else {
        format!(
            " {attr}=\"{}\" {attr}-opacity=\"{}\"",
            hex(c),
            n(c[3] as f64)
        )
    }
}

/// Bounds used for export: drawn bounds of the roots and their subtrees.
pub fn export_bounds(doc: &Document, roots: &[NodeId]) -> Option<Rect> {
    let mut rects = Vec::new();
    for r in roots {
        if !doc.get(*r).is_some_and(|n| n.visible) {
            continue;
        }
        for id in doc.subtree(*r) {
            let (Some(nd), Some(wr)) = (doc.get(id), doc.world_rect(id)) else {
                continue;
            };
            if nd.is_group() || !doc.is_effectively_visible(id) {
                continue;
            }
            // Children of clipping frames can't draw outside them.
            if doc.ancestors(id).iter().any(|a| {
                matches!(
                    doc.get(*a).map(|x| &x.kind),
                    Some(NodeKind::Frame { clip: true })
                )
            }) {
                continue;
            }
            // Blurs on the layer or an ancestor smear it past its box.
            let reach: f64 = std::iter::once(id)
                .chain(doc.ancestors(id))
                .filter_map(|a| doc.get(a))
                .map(|a| crate::render::filters::reach(&a.style.filters))
                .sum();
            rects.push(
                draw::draw_bounds(nd, wr)
                    .union(&style_bounds(nd, wr))
                    .inflate(reach),
            );
        }
    }
    Rect::union_all(&rects).map(|r| {
        Rect::new(
            r.x.floor(),
            r.y.floor(),
            (r.right().ceil() - r.x.floor()).max(1.0),
            (r.bottom().ceil() - r.y.floor()).max(1.0),
        )
    })
}

/// Extra reach of outer shadows and the outline beyond the box, as an inflated rect.
fn style_bounds(nd: &Node, wr: Rect) -> Rect {
    let mut r = wr;
    for sh in nd.style.shadows.iter().filter(|s| s.visible && !s.inset) {
        let g = (sh.spread + sh.blur * 1.5).max(0.0);
        r = r.union(&wr.translate(crate::geom::v2(sh.x, sh.y)).inflate(g));
    }
    if let Some(o) = nd.style.outline.filter(|o| o.visible && o.width > 0.0) {
        r = r.union(&wr.inflate((o.offset + o.width).max(0.0)));
    }
    r
}

fn has_box_style(nd: &Node) -> bool {
    nd.style.shadows.iter().any(|s| s.visible)
        || (!nd.is_group()
            && !matches!(nd.kind, NodeKind::Text { .. })
            && (nd.style.outline.is_some_and(|o| o.visible && o.width > 0.0)
                || nd.style.stroke_sides.is_some()))
}

fn is_box(nd: &Node) -> bool {
    matches!(
        nd.kind,
        NodeKind::Frame { .. } | NodeKind::Rect | NodeKind::Sticky { .. }
    )
}

/// The node's shape grown by `d` on every side (negative shrinks). Boxes and ellipses are
/// rebuilt exactly; other shapes are returned unchanged and handled by a morphology filter.
fn grown_path(nd: &Node, wr: Rect, d: f64) -> Option<VPath> {
    let r = wr.inflate(d);
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    match nd.kind {
        NodeKind::Frame { .. } | NodeKind::Rect => Some(vector::rounded_rect(
            r,
            nd.style.corner_radii().map(|x| (x + d).max(0.0)),
        )),
        NodeKind::Ellipse => Some(vector::ellipse(r)),
        _ => draw::shape_path(nd, wr),
    }
}

fn exact_grow(nd: &Node) -> bool {
    matches!(
        nd.kind,
        NodeKind::Frame { .. } | NodeKind::Rect | NodeKind::Ellipse
    )
}

struct Writer<'a> {
    doc: &'a Document,
    out: String,
    defs: String,
    next_def: usize,
    noted_backdrop: bool,
    /// Text stroke (and its color with opacity applied) for the glyph paths being written.
    text_stroke: Option<(crate::model::TextStroke, [f32; 4])>,
}

impl Writer<'_> {
    fn def_id(&mut self, prefix: &str) -> String {
        self.next_def += 1;
        format!("{prefix}{}", self.next_def)
    }

    fn stops(&mut self, stops: &[Stop], opacity: f32) -> String {
        let mut s = String::new();
        for st in stops {
            let c: Color = st.color;
            let a = c.a as f64 / 255.0 * opacity as f64;
            let _ = write!(
                s,
                "<stop offset=\"{}\" stop-color=\"#{:02x}{:02x}{:02x}\"{}/>",
                n(st.pos),
                c.r,
                c.g,
                c.b,
                if a < 0.999 {
                    format!(" stop-opacity=\"{}\"", n(a))
                } else {
                    String::new()
                }
            );
        }
        s
    }

    /// The fill attribute(s) for a paint, adding defs as needed. Images return None and are
    /// written as clipped `<image>` elements instead.
    fn fill_attr(&mut self, paint: &PaintSpec) -> Option<String> {
        Some(match paint {
            PaintSpec::Solid(c) => color_attr("fill", *c),
            PaintSpec::Linear {
                p0,
                p1,
                stops,
                opacity,
            } => {
                let id = self.def_id("g");
                let st = self.stops(stops, *opacity);
                let _ = write!(
                    self.defs,
                    "<linearGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">{st}</linearGradient>",
                    n(p0.x),
                    n(p0.y),
                    n(p1.x),
                    n(p1.y)
                );
                format!(" fill=\"url(#{id})\"")
            }
            PaintSpec::Radial {
                center,
                rx,
                ry,
                stops,
                opacity,
            } => {
                let id = self.def_id("g");
                let st = self.stops(stops, *opacity);
                let _ = write!(
                    self.defs,
                    "<radialGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" cx=\"0\" cy=\"0\" r=\"1\" gradientTransform=\"matrix({} {} {} {} {} {})\">{st}</radialGradient>",
                    n(rx.x),
                    n(rx.y),
                    n(ry.x),
                    n(ry.y),
                    n(center.x),
                    n(center.y)
                );
                format!(" fill=\"url(#{id})\"")
            }
            PaintSpec::Image { .. } => return None,
        })
    }

    fn ops(&mut self, ops: &[DrawOp], ind: &str) {
        for op in ops {
            match op {
                DrawOp::Fill {
                    path,
                    paint,
                    even_odd,
                } => {
                    let rule = if *even_odd {
                        " fill-rule=\"evenodd\""
                    } else {
                        ""
                    };
                    let d = path.to_svg();
                    match self.fill_attr(paint) {
                        Some(fill) => {
                            let _ = writeln!(self.out, "{ind}<path d=\"{d}\"{fill}{rule}/>");
                        }
                        None => {
                            let PaintSpec::Image {
                                asset,
                                place,
                                tile,
                                opacity,
                            } = paint
                            else {
                                unreachable!()
                            };
                            let Some(a) = assets::get(asset) else {
                                continue;
                            };
                            let href =
                                format!("data:{};base64,{}", a.mime(), assets::base64(&a.bytes));
                            let op = if *opacity < 0.999 {
                                format!(" opacity=\"{}\"", n(*opacity as f64))
                            } else {
                                String::new()
                            };
                            if *tile {
                                let id = self.def_id("p");
                                let _ = write!(
                                    self.defs,
                                    "<pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"><image href=\"{href}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\"/></pattern>",
                                    n(place.x),
                                    n(place.y),
                                    n(place.w),
                                    n(place.h),
                                    n(place.w),
                                    n(place.h)
                                );
                                let _ = writeln!(
                                    self.out,
                                    "{ind}<path d=\"{d}\" fill=\"url(#{id})\"{rule}{op}/>"
                                );
                            } else {
                                let id = self.def_id("c");
                                let _ = write!(
                                    self.defs,
                                    "<clipPath id=\"{id}\"><path d=\"{d}\"{}/></clipPath>",
                                    rule.replace("fill-rule", "clip-rule")
                                );
                                let _ = writeln!(
                                    self.out,
                                    "{ind}<image href=\"{href}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" clip-path=\"url(#{id})\"{op}/>",
                                    n(place.x),
                                    n(place.y),
                                    n(place.w),
                                    n(place.h)
                                );
                            }
                        }
                    }
                }
                DrawOp::Stroke {
                    path,
                    color,
                    width,
                    cap,
                    join,
                    dash,
                } => {
                    let cap = match cap {
                        crate::model::Cap::Butt => "",
                        crate::model::Cap::Round => " stroke-linecap=\"round\"",
                        crate::model::Cap::Square => " stroke-linecap=\"square\"",
                    };
                    let join = match join {
                        crate::model::Join::Miter => "",
                        crate::model::Join::Round => " stroke-linejoin=\"round\"",
                        crate::model::Join::Bevel => " stroke-linejoin=\"bevel\"",
                    };
                    let dash = if dash.is_empty() {
                        String::new()
                    } else {
                        let v: Vec<String> = dash.iter().map(|d| n(*d)).collect();
                        format!(" stroke-dasharray=\"{}\"", v.join(" "))
                    };
                    let _ = writeln!(
                        self.out,
                        "{ind}<path d=\"{}\" fill=\"none\"{} stroke-width=\"{}\"{cap}{join}{dash}/>",
                        path.to_svg(),
                        color_attr("stroke", *color),
                        n(*width)
                    );
                }
                DrawOp::Glyphs {
                    face,
                    size,
                    color,
                    glyphs,
                } => {
                    let mut d = String::new();
                    for (gid, o) in glyphs {
                        d.push_str(&text::glyph_path(*face, *gid, *o, *size).to_svg());
                    }
                    if !d.is_empty() {
                        let stroke = match self.text_stroke {
                            Some((ts, c)) => format!(
                                "{} stroke-width=\"{}\"{}",
                                color_attr("stroke", c),
                                n(ts.width),
                                if ts.above_fill {
                                    ""
                                } else {
                                    " paint-order=\"stroke\""
                                }
                            ),
                            None => String::new(),
                        };
                        let _ = writeln!(
                            self.out,
                            "{ind}<path d=\"{d}\"{}{stroke}/>",
                            color_attr("fill", *color)
                        );
                    }
                }
            }
        }
    }

    /// Outer shadows, bottom of the list first, drawn behind the node. Each is a blurred,
    /// offset copy of the shape; the shape itself is knocked out like CSS does.
    fn outer_shadows(&mut self, nd: &Node, wr: Rect, opacity: f64, ind: &str) {
        for sh in nd
            .style
            .shadows
            .iter()
            .rev()
            .filter(|s| s.visible && !s.inset && !s.drop)
        {
            let Some(path) = draw::shadow_path(nd, wr) else {
                return;
            };
            let exact = exact_grow(nd);
            let grown = if exact {
                grown_path(nd, wr, sh.spread)
            } else {
                Some(path.clone())
            };
            let Some(grown) = grown else { continue };
            let reach = sh.blur * 1.5 + sh.spread.max(0.0) + 1.0;
            let region = wr.translate(crate::geom::v2(sh.x, sh.y)).inflate(reach);
            let region = region.union(&wr.inflate(1.0));
            let fid = self.def_id("sh");
            let mid = self.def_id("sm");
            let morph = self.morphology(sh.spread, exact);
            let blur = self.blur(
                sh.blur,
                if morph.is_empty() { "SourceAlpha" } else { "m" },
                "b",
            );
            let a = sh.color.a as f64 / 255.0 * opacity;
            let _ = write!(
                self.defs,
                "<filter id=\"{fid}\" filterUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" color-interpolation-filters=\"sRGB\">{morph}{blur}<feOffset in=\"b\" dx=\"{}\" dy=\"{}\" result=\"o\"/><feFlood flood-color=\"{}\" flood-opacity=\"{}\"/><feComposite in2=\"o\" operator=\"in\"/></filter>",
                n(region.x),
                n(region.y),
                n(region.w),
                n(region.h),
                n(sh.x),
                n(sh.y),
                hex(sh.color.to_f32(1.0)),
                n(a)
            );
            let _ = write!(
                self.defs,
                "<mask id=\"{mid}\" maskUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#fff\"/><path d=\"{}\" fill=\"#000\"/></mask>",
                n(region.x),
                n(region.y),
                n(region.w),
                n(region.h),
                n(region.x),
                n(region.y),
                n(region.w),
                n(region.h),
                path.to_svg()
            );
            let _ = writeln!(
                self.out,
                "{ind}<g mask=\"url(#{mid})\"><path d=\"{}\" fill=\"#000\" filter=\"url(#{fid})\" data-shadow=\"outer\"/></g>",
                grown.to_svg()
            );
        }
    }

    /// Inner shadows: the inverted shape, offset and blurred, clipped to the shape.
    fn inner_shadows(&mut self, nd: &Node, wr: Rect, opacity: f64, ind: &str) {
        for sh in nd
            .style
            .shadows
            .iter()
            .rev()
            .filter(|s| s.visible && s.inset)
        {
            let Some(path) = draw::shadow_path(nd, wr) else {
                return;
            };
            let exact = exact_grow(nd);
            let grown = if exact {
                grown_path(nd, wr, -sh.spread)
            } else {
                Some(path.clone())
            };
            // A spread past the middle of the box leaves nothing to keep unshadowed.
            let reach = sh.blur * 1.5 + sh.x.abs().max(sh.y.abs()) + sh.spread.max(0.0) + 2.0;
            let region = wr.inflate(reach);
            let fid = self.def_id("si");
            let cid = self.def_id("sc");
            let morph = self.morphology(-sh.spread, exact);
            let blur = self.blur(sh.blur, "o", "x");
            let a = sh.color.a as f64 / 255.0 * opacity;
            let _ = write!(
                self.defs,
                "<filter id=\"{fid}\" filterUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" color-interpolation-filters=\"sRGB\">{morph}<feComponentTransfer in=\"{}\" result=\"i\"><feFuncA type=\"table\" tableValues=\"1 0\"/></feComponentTransfer><feOffset in=\"i\" dx=\"{}\" dy=\"{}\" result=\"o\"/>{blur}<feFlood flood-color=\"{}\" flood-opacity=\"{}\"/><feComposite in2=\"x\" operator=\"in\"/></filter><clipPath id=\"{cid}\"><path d=\"{}\"/></clipPath>",
                n(region.x),
                n(region.y),
                n(region.w),
                n(region.h),
                if morph.is_empty() { "SourceAlpha" } else { "m" },
                n(sh.x),
                n(sh.y),
                hex(sh.color.to_f32(1.0)),
                n(a),
                path.to_svg()
            );
            let g = match grown {
                Some(g) => g.to_svg(),
                // Spread ate the whole shape: the entire box is shadowed.
                None => path.to_svg(),
            };
            let _ = writeln!(
                self.out,
                "{ind}<g clip-path=\"url(#{cid})\"><path d=\"{g}\" fill=\"#000\" filter=\"url(#{fid})\" data-shadow=\"inner\"/></g>"
            );
        }
    }

    /// A Gaussian blur with CSS semantics (sigma = blur / 2); a zero blur passes the input on.
    fn blur(&self, blur: f64, input: &str, result: &str) -> String {
        if blur > 0.0 {
            format!(
                "<feGaussianBlur in=\"{input}\" stdDeviation=\"{}\" result=\"{result}\"/>",
                n(blur / 2.0)
            )
        } else {
            format!("<feOffset in=\"{input}\" dx=\"0\" dy=\"0\" result=\"{result}\"/>")
        }
    }

    /// Spread for shapes that can't be rebuilt at a new size.
    fn morphology(&self, spread: f64, exact: bool) -> String {
        if exact || spread == 0.0 {
            String::new()
        } else {
            format!(
                "<feMorphology in=\"SourceAlpha\" operator=\"{}\" radius=\"{}\" result=\"m\"/>",
                if spread > 0.0 { "dilate" } else { "erode" },
                n(spread.abs())
            )
        }
    }

    /// Unequal per-side borders, drawn inside the box.
    fn side_borders(&mut self, nd: &Node, wr: Rect, opacity: f64, ind: &str) {
        let (Some(w), Some(col)) = (nd.style.stroke_sides, nd.style.stroke) else {
            return;
        };
        if !is_box(nd) || w.iter().all(|x| *x <= 0.0) || nd.style.stroke_side_colors.is_some() {
            return;
        }
        let Some(path) = draw::shape_path(nd, wr) else {
            return;
        };
        let c = col.to_f32(opacity);
        let [t, r, b, l] = w;
        if nd.style.dash.is_empty() {
            // Outer shape minus the padding box: one even-odd ring.
            let inner = Rect::new(
                wr.x + l,
                wr.y + t,
                (wr.w - l - r).max(0.0),
                (wr.h - t - b).max(0.0),
            );
            let [tl, tr, br, bl] = nd.style.corner_radii();
            let radii = [
                (tl - t.max(l)).max(0.0),
                (tr - t.max(r)).max(0.0),
                (br - b.max(r)).max(0.0),
                (bl - b.max(l)).max(0.0),
            ];
            let _ = writeln!(
                self.out,
                "{ind}<path d=\"{} {}\" fill-rule=\"evenodd\"{} data-border=\"sides\"/>",
                path.to_svg(),
                vector::rounded_rect(inner, radii).to_svg(),
                color_attr("fill", c)
            );
        } else {
            let cid = self.def_id("bc");
            let _ = write!(
                self.defs,
                "<clipPath id=\"{cid}\"><path d=\"{}\"/></clipPath>",
                path.to_svg()
            );
            let dash: Vec<String> = nd.style.dash.iter().map(|d| n(*d)).collect();
            let lines = [
                (t, (wr.x, wr.y + t / 2.0), (wr.right(), wr.y + t / 2.0)),
                (
                    r,
                    (wr.right() - r / 2.0, wr.y),
                    (wr.right() - r / 2.0, wr.bottom()),
                ),
                (
                    b,
                    (wr.x, wr.bottom() - b / 2.0),
                    (wr.right(), wr.bottom() - b / 2.0),
                ),
                (l, (wr.x + l / 2.0, wr.y), (wr.x + l / 2.0, wr.bottom())),
            ];
            let _ = writeln!(
                self.out,
                "{ind}<g clip-path=\"url(#{cid})\" data-border=\"sides\">"
            );
            for (width, a, z) in lines.into_iter().filter(|l| l.0 > 0.0) {
                let _ = writeln!(
                    self.out,
                    "{ind}  <path d=\"M{} {}L{} {}\" fill=\"none\"{} stroke-width=\"{}\" stroke-dasharray=\"{}\"/>",
                    n(a.0),
                    n(a.1),
                    n(z.0),
                    n(z.1),
                    color_attr("stroke", c),
                    n(width),
                    dash.join(" ")
                );
            }
            let _ = writeln!(self.out, "{ind}</g>");
        }
    }

    fn outline_of(&mut self, nd: &Node, wr: Rect, op: f64, ind: &str) {
        if let Some(o) = nd.style.outline.filter(|o| o.visible && o.width > 0.0)
            && !nd.is_group()
            && !matches!(nd.kind, NodeKind::Text { .. })
        {
            self.outline(nd, wr, o, op, ind);
        }
    }

    /// Drop shadows as a CSS-style chain of `feDropShadow` primitives on the node's group, so
    /// they follow everything the node draws, children included, and the region they need.
    /// Each primitive reads the previous result, so the chain can follow layer filters.
    fn drop_chain(nd: &Node, wr: Rect, opacity: f64) -> Option<(String, Rect)> {
        let shadows: Vec<&crate::model::Shadow> = nd
            .style
            .shadows
            .iter()
            .filter(|s| s.visible && !s.inset && s.drop)
            .collect();
        if shadows.is_empty() {
            return None;
        }
        let mut region = wr;
        // Each shadow is cast from the layer plus the ones before it, so offsets add up.
        let mut at = crate::geom::v2(0.0, 0.0);
        let mut reach = 0.0;
        let mut prims = String::new();
        // CSS order: the first drop-shadow() is cast first, and the next one is cast from the
        // layer plus that shadow, so it ends up underneath.
        for (i, sh) in shadows.iter().enumerate() {
            at = at + crate::geom::v2(sh.x, sh.y);
            reach += sh.blur * 1.5;
            region = region.union(&wr.translate(at).inflate(reach + 1.0));
            let a = sh.color.a as f64 / 255.0 * opacity;
            let input = if i == 0 {
                String::new()
            } else {
                format!(" in=\"d{}\"", i - 1)
            };
            let _ = write!(
                prims,
                "<feDropShadow{input} dx=\"{}\" dy=\"{}\" stdDeviation=\"{}\" flood-color=\"{}\" flood-opacity=\"{}\" result=\"d{i}\"/>",
                n(sh.x),
                n(sh.y),
                n(sh.blur / 2.0),
                hex(sh.color.to_f32(1.0)),
                n(a)
            );
        }
        // Children can reach outside the box: leave generous room.
        let region = region.inflate(region.w.max(region.h) * 0.5);
        Some((prims, region))
    }

    /// The outline: a stroke around the box, `offset` away from its edge.
    fn outline(&mut self, nd: &Node, wr: Rect, o: Outline, opacity: f64, ind: &str) {
        let d = o.offset + o.width / 2.0;
        let r = wr.inflate(d);
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let path = match nd.kind {
            NodeKind::Ellipse => vector::ellipse(r),
            _ => vector::rounded_rect(r, nd.style.corner_radii().map(|x| (x + d).max(0.0))),
        };
        let w = o.width;
        let dash = match o.style {
            LineStyle::Solid => String::new(),
            LineStyle::Dashed => format!(" stroke-dasharray=\"{} {}\"", n(w * 3.0), n(w * 3.0)),
            LineStyle::Dotted => format!(
                " stroke-dasharray=\"0 {}\" stroke-linecap=\"round\"",
                n(w * 2.0)
            ),
        };
        let _ = writeln!(
            self.out,
            "{ind}<path d=\"{}\" fill=\"none\"{} stroke-width=\"{}\"{dash} data-outline=\"1\"/>",
            path.to_svg(),
            color_attr("stroke", o.color.to_f32(opacity)),
            n(w)
        );
    }

    /// The `filter` attribute for a layer's visible filters (blur and the color functions as
    /// an feGaussianBlur / feColorMatrix chain), adding its definition. Backdrop filters have
    /// no SVG equivalent and are skipped.
    /// The primitives for a node's visible layer filters, and the region they need.
    fn layer_chain(&mut self, id: NodeId, nd: &Node, wr: Rect) -> Option<(String, Rect)> {
        let list = crate::render::filters::visible(&nd.style.filters);
        if !nd.style.backdrop_filters.iter().any(|f| f.visible) && list.is_empty() {
            return None;
        }
        if nd.style.backdrop_filters.iter().any(|f| f.visible) && !self.noted_backdrop {
            self.noted_backdrop = true;
            self.defs
                .push_str("<!-- backdrop-filter has no SVG equivalent and is not exported -->");
        }
        if list.is_empty() {
            return None;
        }
        let reach = crate::render::filters::reach(&nd.style.filters);
        let region = export_bounds(self.doc, &[id])
            .unwrap_or(wr)
            .union(&wr)
            .inflate(reach + 2.0);
        let mut chain = String::new();
        for f in &list {
            if f.kind == crate::model::FilterKind::Blur {
                let _ = write!(
                    chain,
                    "<feGaussianBlur stdDeviation=\"{}\"/>",
                    n(f.value.max(0.0) / 2.0)
                );
            } else if let Some(m) = crate::render::filters::color_matrix(f.kind, f.value) {
                let vals: Vec<String> = m.iter().map(|v| n(*v as f64)).collect();
                let _ = write!(
                    chain,
                    "<feColorMatrix type=\"matrix\" values=\"{}\"/>",
                    vals.join(" ")
                );
            }
        }
        Some((chain, region))
    }

    /// The `filter` attribute for a node: its layer filters, then its drop shadows (CSS
    /// applies `drop-shadow()` after the other functions in `filter`).
    fn node_filter(&mut self, id: NodeId, nd: &Node, wr: Rect, opacity: f64) -> String {
        let layer = self.layer_chain(id, nd, wr);
        let drop = Self::drop_chain(nd, wr, opacity);
        let (prefix, extra) = match (&layer, &drop) {
            (None, None) => return String::new(),
            (_, Some(_)) => ("df", " data-shadow=\"drop\""),
            (Some(_), None) => ("fx", ""),
        };
        let mut chain = String::new();
        let mut region: Option<Rect> = None;
        for (prims, r) in layer.iter().chain(drop.iter()) {
            chain.push_str(prims);
            region = Some(region.map_or(*r, |u| u.union(r)));
        }
        let region = region.unwrap_or(wr);
        let fid = self.def_id(prefix);
        let _ = write!(
            self.defs,
            "<filter id=\"{fid}\" filterUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" color-interpolation-filters=\"sRGB\"{extra}>{chain}</filter>",
            n(region.x),
            n(region.y),
            n(region.w),
            n(region.h)
        );
        format!(" filter=\"url(#{fid})\"")
    }

    fn node(&mut self, id: NodeId, opacity: f64, depth: usize) {
        let doc = self.doc;
        let Some(nd) = doc.get(id) else { return };
        if !nd.visible {
            return;
        }
        let wr = doc.world_rect(id).unwrap();
        let ind = "  ".repeat(depth + 1);
        let op = opacity * nd.style.opacity;
        let blend = if nd.style.blend != BlendMode::Normal {
            format!(" style=\"mix-blend-mode:{}\"", nd.style.blend.css())
        } else {
            String::new()
        };
        let filter = self.node_filter(id, nd, wr, op);
        let label = esc(&nd.name);
        let aria = match &nd.kind {
            NodeKind::Text { text, .. } => format!(" aria-label=\"{}\"", esc(text)),
            _ => String::new(),
        };
        let _ = writeln!(
            self.out,
            "{ind}<g id=\"n{}\" data-name=\"{label}\"{aria}{blend}{filter}{}>",
            id.0,
            crate::mcp::css::svg_attrs(&nd.style.other_css)
        );
        let inner_ind = format!("{ind}  ");
        self.text_stroke = draw::text_stroke(nd).map(|t| (t, t.color.to_f32(op)));
        if has_box_style(nd) {
            // Shadows, outline and per-side borders are written here, so the shared draw
            // ops get a copy of the node without them.
            let mut plain = nd.clone();
            plain.style.shadows.clear();
            plain.style.outline = None;
            // Side borders with different colors come from the shared ops (they are
            // wedges); plain ones are written by `side_borders`.
            let colored = plain.style.stroke_side_colors.is_some();
            if !colored && plain.style.stroke_sides.take().is_some() {
                plain.style.stroke = None;
            }
            self.outer_shadows(nd, wr, op, &inner_ind);
            let d = draw::node_draw_with(&plain, wr, op, false);
            let split = d.fills_end.min(d.ops.len());
            self.ops(&d.ops[..split], &inner_ind);
            self.inner_shadows(nd, wr, op, &inner_ind);
            self.ops(&d.ops[split..], &inner_ind);
            self.side_borders(nd, wr, op, &inner_ind);
            if !draw::outline_after_children(nd) {
                self.outline_of(nd, wr, op, &inner_ind);
            }
        } else {
            let d = draw::node_draw_with(nd, wr, op, false);
            self.ops(&d.ops, &inner_ind);
        }
        self.text_stroke = None;
        if !nd.children.is_empty() {
            let clip = matches!(nd.kind, NodeKind::Frame { clip: true });
            if clip {
                let cid = self.def_id("clip");
                let path = draw::shape_path(nd, wr).unwrap_or_default();
                let _ = write!(
                    self.defs,
                    "<clipPath id=\"{cid}\"><path d=\"{}\"/></clipPath>",
                    path.to_svg()
                );
                let _ = writeln!(self.out, "{ind}  <g clip-path=\"url(#{cid})\">");
            }
            for c in &nd.children {
                self.node(*c, op, depth + 2);
            }
            if clip {
                let _ = writeln!(self.out, "{ind}  </g>");
            }
            if draw::outline_after_children(nd) {
                self.outline_of(nd, wr, op, &inner_ind);
            }
        }
        let _ = writeln!(self.out, "{ind}</g>");
    }
}

/// Export the given roots (or all top-level nodes) to an SVG string.
pub fn export(
    doc: &Document,
    roots: Option<&[NodeId]>,
    background: Option<Color>,
) -> Option<String> {
    let roots: Vec<NodeId> = roots
        .map(|r| r.to_vec())
        .unwrap_or_else(|| doc.root.clone());
    let b = export_bounds(doc, &roots)?;
    export_in(doc, &roots, b, background)
}

/// Export `roots` into the view box `b`.
pub fn export_in(
    doc: &Document,
    roots: &[NodeId],
    b: Rect,
    background: Option<Color>,
) -> Option<String> {
    let mut w = Writer {
        doc,
        out: String::new(),
        defs: String::new(),
        next_def: 0,
        noted_backdrop: false,
        text_stroke: None,
    };
    if let Some(bg) = background {
        let _ = writeln!(
            w.out,
            r#"  <rect x="{}" y="{}" width="{}" height="{}"{}/>"#,
            n(b.x),
            n(b.y),
            n(b.w),
            n(b.h),
            color_attr("fill", bg.to_f32(1.0))
        );
    }
    for id in roots {
        let op = draw::inherited_opacity(doc, *id);
        w.node(*id, op, 0);
    }
    let mut s = String::new();
    let _ = writeln!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{} {} {} {}">"#,
        n(b.w),
        n(b.h),
        n(b.x),
        n(b.y),
        n(b.w),
        n(b.h)
    );
    let _ = writeln!(s, "<title>{}</title>", esc(&doc.name));
    if !w.defs.is_empty() {
        let _ = writeln!(s, "<defs>{}</defs>", w.defs);
    }
    s.push_str(&w.out);
    s.push_str("</svg>\n");
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    use crate::geom::Rect;
    use crate::model::{Paint, Shadow};

    #[test]
    fn svg_is_well_formed_and_contains_all_kinds() {
        let mut ed = demo::showcase();
        let mut g =
            crate::model::Node::new(NodeId(0), NodeKind::Rect, Rect::new(0.0, 0.0, 50.0, 50.0));
        g.style.fills = vec![
            Paint::linear(Color::BLACK, Color::WHITE),
            Paint::radial(Color::WHITE, Color::rgba(0, 0, 0, 0)),
        ];
        g.style.blend = BlendMode::Multiply;
        g.style.dash = vec![4.0, 2.0];
        g.style.stroke = Some(Color::BLACK);
        ed.add_node(g, None);
        let svg = export(&ed.doc, None, Some(Color::WHITE)).unwrap();
        for tag in [
            "<svg",
            "<path",
            "clipPath",
            "linearGradient",
            "radialGradient",
            "mix-blend-mode:multiply",
            "stroke-dasharray",
            "</svg>",
        ] {
            assert!(svg.contains(tag), "missing {tag}");
        }
        assert_eq!(svg.matches("<g").count(), svg.matches("</g>").count());
        assert!(!svg.contains("NaN"));
    }

    fn box_doc(f: impl FnOnce(&mut crate::model::Node)) -> crate::editor::Editor {
        let mut ed = crate::editor::Editor::default();
        let mut nd =
            crate::model::Node::new(NodeId(0), NodeKind::Rect, Rect::new(40.0, 40.0, 60.0, 40.0));
        nd.style.fills = vec![Paint::solid(Color::WHITE)];
        f(&mut nd);
        ed.add_node(nd, None);
        ed
    }

    fn render(svg: &str) -> resvg::tiny_skia::Pixmap {
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).expect("valid svg");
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
        pm
    }

    fn luma(pm: &resvg::tiny_skia::Pixmap, x: u32, y: u32) -> f32 {
        let p = pm.pixel(x, y).unwrap();
        // Composite over white.
        let a = p.alpha() as f32 / 255.0;
        (p.red() as f32 + (1.0 - a) * 255.0) / 255.0
    }

    #[test]
    fn outer_shadow_darkens_below_the_box() {
        let ed = box_doc(|nd| {
            nd.style.shadows = vec![Shadow {
                x: 0.0,
                y: 10.0,
                blur: 8.0,
                spread: 0.0,
                color: Color::rgba(0, 0, 0, 200),
                ..Shadow::default()
            }];
        });
        let svg = export(&ed.doc, None, Some(Color::WHITE)).unwrap();
        for tag in [
            "<filter",
            "feGaussianBlur",
            "feOffset",
            "feFlood",
            "feComposite",
            "<mask",
        ] {
            assert!(svg.contains(tag), "missing {tag}");
        }
        assert!(!svg.contains("NaN"));
        let pm = render(&svg);
        let b = export_bounds(&ed.doc, &ed.doc.root).unwrap();
        // The view box grew to hold the shadow, below the box and on its sides.
        assert!(b.bottom() > 80.0 + 10.0 && b.x < 40.0);
        let (cx, below) = ((70.0 - b.x) as u32, (80.0 + 5.0 - b.y) as u32);
        assert!(luma(&pm, cx, below) < 0.8, "{}", luma(&pm, cx, below));
        // Inside the box the shadow is knocked out (white fill), far away it is white.
        assert!(luma(&pm, cx, (60.0 - b.y) as u32) > 0.99);
        assert!(luma(&pm, 0, 0) > 0.99);
    }

    #[test]
    fn inner_shadow_darkens_the_edge_inside() {
        let ed = box_doc(|nd| {
            nd.style.shadows = vec![Shadow {
                inset: true,
                x: 0.0,
                y: 6.0,
                blur: 4.0,
                spread: 0.0,
                color: Color::rgba(0, 0, 0, 220),
                ..Shadow::default()
            }];
        });
        let svg = export(&ed.doc, None, Some(Color::WHITE)).unwrap();
        assert!(svg.contains("feComponentTransfer") && svg.contains("data-shadow=\"inner\""));
        let pm = render(&svg);
        let b = export_bounds(&ed.doc, &ed.doc.root).unwrap();
        let x = (70.0 - b.x) as u32;
        // y offset pushes shadow down from the top edge.
        assert!(luma(&pm, x, (42.0 - b.y) as u32) < 0.6);
        assert!(luma(&pm, x, (70.0 - b.y) as u32) > 0.95);
    }

    #[test]
    fn outline_and_side_borders_are_exported() {
        let ed = box_doc(|nd| {
            nd.style.outline = Some(Outline {
                color: Color::rgb(255, 0, 0),
                width: 4.0,
                offset: 2.0,
                style: LineStyle::Solid,
                visible: true,
            });
            nd.style.stroke = Some(Color::BLACK);
            nd.style.stroke_width = 8.0;
            nd.style.stroke_sides = Some([8.0, 0.0, 0.0, 0.0]);
        });
        let svg = export(&ed.doc, None, Some(Color::WHITE)).unwrap();
        assert!(svg.contains("data-outline") && svg.contains("data-border=\"sides\""));
        let pm = render(&svg);
        let b = export_bounds(&ed.doc, &ed.doc.root).unwrap();
        let at = |x: f64, y: f64| pm.pixel((x - b.x) as u32, (y - b.y) as u32).unwrap();
        // Top border (black, inside), outline (red) 2..6 px outside the left edge, no right border.
        assert_eq!(at(70.0, 44.0).red(), 0);
        let red = at(40.0 - 4.0, 60.0);
        assert!(red.red() > 200 && red.green() < 60);
        let right_inside = at(97.0, 60.0);
        assert!(right_inside.red() > 240 && right_inside.green() > 240);
        // Dashed sides use clipped lines.
        let ed = box_doc(|nd| {
            nd.style.stroke = Some(Color::BLACK);
            nd.style.stroke_sides = Some([2.0, 2.0, 6.0, 2.0]);
            nd.style.dash = vec![6.0, 3.0];
        });
        let svg = export(&ed.doc, None, None).unwrap();
        assert!(svg.contains("stroke-dasharray=\"6 3\"") && svg.contains("clip-path"));
        render(&svg);
    }

    #[test]
    fn escapes_names() {
        let mut ed = crate::editor::Editor::default();
        let mut n =
            crate::model::Node::new(NodeId(0), NodeKind::Rect, Rect::new(0.0, 0.0, 5.0, 5.0));
        n.name = "<a & \"b\">".into();
        ed.add_node(n, None);
        let svg = export(&ed.doc, None, None).unwrap();
        assert!(svg.contains("&lt;a &amp; &quot;b&quot;&gt;"));
    }

    #[test]
    fn image_fills_embed_data_urls() {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 128, 255, 255]));
        let id = assets::register_rgba(&img);
        let mut ed = crate::editor::Editor::default();
        let mut node =
            crate::model::Node::new(NodeId(0), NodeKind::Rect, Rect::new(0.0, 0.0, 40.0, 20.0));
        node.style.fills = vec![Paint::Image {
            asset: id,
            mode: crate::model::ImageMode::Fill,
            opacity: 1.0,
        }];
        ed.add_node(node, None);
        let svg = export(&ed.doc, None, None).unwrap();
        assert!(svg.contains("data:image/png;base64,"));
        assert!(svg.contains("<image"));
    }
}
