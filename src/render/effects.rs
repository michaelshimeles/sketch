//! Box shadows as geometry. The renderer is one tessellated pass with no offscreen targets,
//! so a Gaussian blur is approximated with rings: the shape's contour is offset to a series
//! of distances and the alpha between neighboring rings follows the blur's error-function
//! profile. Outer shadows are a core fill plus that ring ramp; inner shadows are the same
//! ramp around the shifted, shrunk shape, clipped to the shape's own outline.

use super::draw::{self, rgba};
use super::mesh::{Mesh, Vertex};
use super::tess::{Piece, Tess};
use crate::geom::{Rect, V2, v2};
use crate::model::{Node, NodeKind, Shadow};
use std::f64::consts::PI;

/// Ring count across a blur (each side of the edge counts half).
const RING_STEPS: usize = 14;
/// Smallest blur we build rings for; below it the edge is a ~1px feather.
const MIN_BLUR: f64 = 0.5;

// ---------------------------------------------------------------------------------- contours

struct Slot {
    p: V2,
    /// Outward normals of the edge before and after this vertex.
    na: V2,
    nb: V2,
    /// Signed turn from `na` to `nb`; positive at convex corners.
    theta: f64,
    /// Points this vertex expands to (1 for smooth vertices, more at sharp corners).
    steps: usize,
    /// Radius of curvature at a smooth vertex.
    rho: f64,
    /// The arc this vertex belongs to, as the point and normal of the straight edge before
    /// it and after it. Past `rho` an arc shrinks into the corner those edges meet at.
    arc: Option<(V2, V2, V2, V2)>,
}

/// A closed polygon that can be offset by any distance, rounding corners that open up.
struct Contour {
    slots: Vec<Slot>,
}

fn cross(a: V2, b: V2) -> f64 {
    a.x * b.y - a.y * b.x
}

fn rot(n: V2, a: f64) -> V2 {
    let (s, c) = a.sin_cos();
    v2(n.x * c - n.y * s, n.x * s + n.y * c)
}

impl Contour {
    fn new(pts: &[V2]) -> Option<Contour> {
        let mut p: Vec<V2> = Vec::with_capacity(pts.len());
        for q in pts {
            if p.last().is_none_or(|l| l.dist(*q) > 1e-7) {
                p.push(*q);
            }
        }
        while p.len() > 1 && p[0].dist(p[p.len() - 1]) <= 1e-7 {
            p.pop();
        }
        if p.len() < 3 {
            return None;
        }
        let area: f64 = (0..p.len())
            .map(|i| cross(p[i], p[(i + 1) % p.len()]))
            .sum();
        if area.abs() < 1e-9 {
            return None;
        }
        if area < 0.0 {
            p.reverse();
        }
        let n = p.len();
        let normal = |i: usize| {
            let e = p[(i + 1) % n] - p[i];
            v2(e.y, -e.x).normalized()
        };
        let slots = (0..n)
            .map(|i| {
                let (na, nb) = (normal((i + n - 1) % n), normal(i));
                let theta = cross(na, nb).atan2(na.dot(nb));
                let steps = if theta.abs() < 0.12 {
                    1
                } else {
                    (theta.abs() / (PI / 8.0)).ceil() as usize + 1
                };
                let len = p[i].dist(p[(i + n - 1) % n]).min(p[i].dist(p[(i + 1) % n]));
                Slot {
                    p: p[i],
                    na,
                    nb,
                    theta,
                    steps,
                    rho: if theta.abs() > 1e-6 {
                        len / theta.abs()
                    } else {
                        f64::INFINITY
                    },
                    arc: None,
                }
            })
            .collect();
        let mut c = Contour { slots };
        c.find_arcs();
        Some(c)
    }

    /// Group runs of smooth, same-direction vertices (rounded corners) into arcs.
    fn find_arcs(&mut self) {
        let n = self.slots.len();
        let curved = |s: &Slot| s.theta.abs() > 1e-4 && s.theta.abs() < 0.7;
        let edge: Vec<f64> = (0..n)
            .map(|i| self.slots[i].p.dist(self.slots[(i + 1) % n].p))
            .collect();
        // Whether the link from slot `i` to the next ends an arc: the turn stops, flips, or
        // the edge is much longer than the chords around it.
        let brk = |i: usize| {
            let (a, b) = (&self.slots[i], &self.slots[(i + 1) % n]);
            !curved(a)
                || !curved(b)
                || a.theta.signum() != b.theta.signum()
                || edge[i] > 2.0 * edge[(i + n - 1) % n].min(edge[(i + 1) % n])
        };
        let brks: Vec<bool> = (0..n).map(brk).collect();
        let Some(start) = (0..n).find(|i| brks[(i + n - 1) % n]) else {
            // A closed curve with no straight or sharp part.
            self.slots.iter_mut().for_each(|s| s.steps = 1);
            return;
        };
        let mut i = 0;
        while i < n {
            let a = (start + i) % n;
            let mut len = 1;
            while curved(&self.slots[a]) && i + len < n && !brks[(start + i + len - 1) % n] {
                len += 1;
            }
            let last = (a + len - 1) % n;
            let total: f64 = (0..len)
                .map(|k| self.slots[(a + k) % n].theta)
                .sum::<f64>()
                .abs();
            if len >= 2 {
                // Flattened curves have several vertices per turn: treat them as smooth.
                // All of an arc collapses at once, at its tightest curvature.
                let rho = (0..len)
                    .map(|k| self.slots[(a + k) % n].rho)
                    .fold(f64::INFINITY, f64::min);
                let arc = (total > 0.2 && total < 2.6).then(|| {
                    (
                        self.slots[a].p,
                        self.slots[a].na,
                        self.slots[last].p,
                        self.slots[last].nb,
                    )
                });
                for k in 0..len {
                    let s = &mut self.slots[(a + k) % n];
                    s.steps = 1;
                    s.rho = rho;
                    s.arc = arc;
                }
            }
            i += len;
        }
    }

    /// The contour moved `d` along its outward normals (inward when negative).
    fn ring(&self, d: f64) -> Vec<V2> {
        let mut out = Vec::with_capacity(self.slots.len());
        for s in &self.slots {
            let c = s.na.dot(s.nb);
            let miter = (s.na + s.nb) / (1.0 + c).max(0.1);
            let opens = d * s.theta > 0.0;
            if s.steps == 1 {
                // A smooth vertex can't shrink past its center of curvature.
                if opens || s.theta.abs() < 1e-6 || d.abs() <= s.rho {
                    out.push(s.p + miter * d);
                } else if let Some((pa, na, pb, nb)) = s.arc {
                    // Past the center of curvature the arc is gone: take the corner
                    // where the offset straight edges meet.
                    let (c1, c2) = (na.dot(pa) + d, nb.dot(pb) + d);
                    let det = cross(na, nb);
                    out.push(v2(
                        (c1 * nb.y - c2 * na.y) / det,
                        (na.x * c2 - nb.x * c1) / det,
                    ));
                } else {
                    out.push(s.p + miter * d.signum() * s.rho);
                }
            } else if opens {
                for j in 0..s.steps {
                    let a = s.theta * j as f64 / (s.steps - 1) as f64;
                    out.push(s.p + rot(s.na, a) * d);
                }
            } else {
                let q = s.p + miter * d;
                out.extend(std::iter::repeat_n(q, s.steps));
            }
        }
        out
    }

    fn is_convex(&self) -> bool {
        self.slots.iter().all(|s| s.theta >= -1e-6)
    }
}

/// Offset a closed polygon by `d` (used for outlines of free-form shapes).
pub fn offset_polygon(pts: &[V2], d: f64) -> Option<Vec<V2>> {
    Contour::new(pts).map(|c| c.ring(d))
}

// ---------------------------------------------------------------------------------- profile

/// Error function (Abramowitz & Stegun 7.1.26).
fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0
        - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-x * x).exp();
    y.copysign(x)
}

/// Gaussian blur of a half plane: 1 well inside, 0 well outside, at signed distance `sd`
/// (negative inside), with CSS sigma = blur / 2. Rescaled so it spans exactly 1 to 0 over
/// `[-blur, blur]`.
fn profile(sd: f64, blur: f64) -> f64 {
    let sigma = blur * 0.5;
    let raw = |x: f64| 0.5 * (1.0 - erf(x / (sigma * std::f64::consts::SQRT_2)));
    let (hi, lo) = (raw(-blur), raw(blur));
    ((raw(sd) - lo) / (hi - lo)).clamp(0.0, 1.0)
}

/// How much weaker a blur of a thin shape is at its middle: the strip of half-width `h`
/// reaches `2*Phi(h/sigma) - 1` where the half plane reaches `Phi(h/sigma)`.
fn thin_amp(h: f64, blur: f64) -> f64 {
    if h >= blur {
        return 1.0;
    }
    let phi = 0.5 * (1.0 + erf(h / (blur * 0.5 * std::f64::consts::SQRT_2)));
    ((2.0 * phi - 1.0) / phi.max(1e-6)).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------------- meshes

fn vtx(p: V2, c: [f32; 4], a: f64) -> Vertex {
    Vertex::solid(
        [p.x as f32, p.y as f32],
        [c[0], c[1], c[2], c[3] * a as f32],
    )
}

/// Triangles between two rings of equal length with alpha `a0` -> `a1`.
fn stitch(m: &mut Mesh, r0: &[V2], a0: f64, r1: &[V2], a1: f64, color: [f32; 4]) {
    let n = r0.len();
    if n < 3 || r1.len() != n {
        return;
    }
    let base = m.vertices.len() as u32;
    m.vertices.extend(r0.iter().map(|p| vtx(*p, color, a0)));
    m.vertices.extend(r1.iter().map(|p| vtx(*p, color, a1)));
    let n32 = n as u32;
    for i in 0..n32 {
        let j = (i + 1) % n32;
        m.indices.extend([
            base + i,
            base + j,
            base + n32 + j,
            base + i,
            base + n32 + j,
            base + n32 + i,
        ]);
    }
}

/// How the inner shadow is confined to the shape.
enum Clip {
    /// Convex outline: clip triangles against its edges.
    Convex(Contour),
    /// Anything else: keep triangles whose center is inside (no partial clipping).
    Inside(Vec<Vec<V2>>),
}

fn inside_even_odd(polys: &[Vec<V2>], q: V2) -> bool {
    let mut inside = false;
    for poly in polys {
        let n = poly.len();
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                inside = !inside;
            }
        }
    }
    inside
}

/// Sutherland-Hodgman against a convex contour, interpolating the alpha attribute.
fn clip_convex(c: &Contour, tri: [(V2, f64); 3]) -> Vec<(V2, f64)> {
    let mut poly: Vec<(V2, f64)> = tri.to_vec();
    for slot in &c.slots {
        if poly.is_empty() {
            break;
        }
        let (a, nrm) = (slot.p, slot.nb);
        let dist = |q: V2| (q - a).dot(nrm);
        if poly.iter().all(|(q, _)| dist(*q) <= 1e-9) {
            continue;
        }
        let mut out = Vec::with_capacity(poly.len() + 2);
        for k in 0..poly.len() {
            let (p0, p1) = (poly[k], poly[(k + 1) % poly.len()]);
            let (d0, d1) = (dist(p0.0), dist(p1.0));
            if d0 <= 0.0 {
                out.push(p0);
            }
            if (d0 <= 0.0) != (d1 <= 0.0) {
                let t = d0 / (d0 - d1);
                out.push((p0.0.lerp(p1.0, t), p0.1 + (p1.1 - p0.1) * t));
            }
        }
        poly = out;
    }
    poly
}

fn emit_clipped(m: &mut Mesh, clip: &Clip, tri: [(V2, f64); 3], color: [f32; 4]) {
    let poly = match clip {
        Clip::Convex(c) => clip_convex(c, tri),
        Clip::Inside(polys) => {
            let ctr = (tri[0].0 + tri[1].0 + tri[2].0) / 3.0;
            if inside_even_odd(polys, ctr) {
                tri.to_vec()
            } else {
                return;
            }
        }
    };
    if poly.len() < 3 {
        return;
    }
    let base = m.vertices.len() as u32;
    m.vertices
        .extend(poly.iter().map(|(p, a)| vtx(*p, color, *a)));
    for k in 1..poly.len() as u32 - 1 {
        m.indices.extend([base, base + k, base + k + 1]);
    }
}

// ---------------------------------------------------------------------------------- shadows

struct Geo {
    contours: Vec<Contour>,
    /// Flattened outline polygons, for clipping.
    polys: Vec<Vec<V2>>,
    inradius: f64,
}

impl Geo {
    fn new(n: &Node, wr: Rect, tol: f64) -> Option<Geo> {
        let path = draw::shape_path(n, wr)?;
        let polys: Vec<Vec<V2>> = path
            .flatten(tol)
            .into_iter()
            .filter(|p| p.closed && p.pts.len() >= 3)
            .map(|p| p.pts)
            .collect();
        let contours: Vec<Contour> = polys.iter().filter_map(|p| Contour::new(p)).collect();
        if contours.is_empty() {
            return None;
        }
        let inradius = match n.kind {
            NodeKind::Frame { .. } | NodeKind::Rect | NodeKind::Ellipse => wr.w.min(wr.h) * 0.5,
            _ => {
                // Distance from the box center to the outline, or ~0 when it is outside.
                let c = wr.center();
                if inside_even_odd(&polys, c) {
                    polys
                        .iter()
                        .flat_map(|p| (0..p.len()).map(move |i| (p[i], p[(i + 1) % p.len()])))
                        .map(|(a, b)| crate::vector::seg_dist(a, b, c))
                        .fold(f64::INFINITY, f64::min)
                } else {
                    0.5
                }
            }
        };
        Some(Geo {
            contours,
            polys,
            inradius: inradius.max(0.5),
        })
    }

    fn outer(&self, tess: &mut Tess, sh: &Shadow, color: [f32; 4]) -> Mesh {
        let mut m = Mesh::default();
        let blur = sh.blur.max(MIN_BLUR);
        let v = v2(sh.x, sh.y);
        let h = self.inradius + sh.spread;
        if h <= 0.0 {
            return m;
        }
        let amp = thin_amp(h, blur);
        let steps = if blur < 2.0 { 4 } else { RING_STEPS };
        let lim = -self.inradius * 0.98;
        for c in &self.contours {
            let rings: Vec<(Vec<V2>, f64)> = (0..=steps)
                .map(|k| {
                    let s = -1.0 + 2.0 * k as f64 / steps as f64;
                    let d = (sh.spread + s * blur).max(lim);
                    let ring: Vec<V2> = c.ring(d).into_iter().map(|p| p + v).collect();
                    (ring, amp * profile(d - sh.spread, blur))
                })
                .collect();
            let (core, a) = &rings[0];
            m.append(
                &tess.fill_polygon(core, [color[0], color[1], color[2], color[3] * *a as f32]),
            );
            for w in rings.windows(2) {
                stitch(&mut m, &w[0].0, w[0].1, &w[1].0, w[1].1, color);
            }
        }
        m
    }

    fn inner(&self, sh: &Shadow, color: [f32; 4]) -> Mesh {
        let mut m = Mesh::default();
        let blur = sh.blur.max(MIN_BLUR);
        let v = v2(sh.x, sh.y);
        let h = self.inradius - sh.spread;
        if h <= 0.0 {
            // The shifted shape has vanished: everything inside is shadow.
            for c in &self.contours {
                let ring = c.ring(0.0);
                let base = m.vertices.len() as u32;
                m.vertices.extend(ring.iter().map(|p| vtx(*p, color, 1.0)));
                for k in 1..ring.len() as u32 - 1 {
                    m.indices.extend([base, base + k, base + k + 1]);
                }
            }
            return m;
        }
        let amp = thin_amp(h, blur);
        let steps = if blur < 2.0 { 4 } else { RING_STEPS };
        let lim = -self.inradius * 0.98;
        let convex = self.contours.len() == 1 && self.contours[0].is_convex();
        for c in &self.contours {
            let clip = if convex {
                Clip::Convex(Contour::new(&c.ring(0.0)).unwrap())
            } else {
                Clip::Inside(self.polys.clone())
            };
            let mut rings: Vec<(Vec<V2>, f64)> = (0..=steps)
                .map(|k| {
                    let s = -1.0 + 2.0 * k as f64 / steps as f64;
                    let d = (-sh.spread + s * blur).max(lim);
                    let ring: Vec<V2> = c.ring(d).into_iter().map(|p| p + v).collect();
                    (ring, 1.0 - amp * profile(d + sh.spread, blur))
                })
                .collect();
            // Past the last ring everything is fully shadowed, out beyond the shape.
            let far = (v.len() + 1.0).max(blur - sh.spread + 1.0);
            rings.push((c.ring(far).into_iter().map(|p| p + v).collect(), 1.0));
            for w in rings.windows(2) {
                let (r0, a0, r1, a1) = (&w[0].0, w[0].1, &w[1].0, w[1].1);
                let n = r0.len();
                if n < 3 || r1.len() != n {
                    continue;
                }
                for i in 0..n {
                    let j = (i + 1) % n;
                    let (p00, p01, p10, p11) = (r0[i], r0[j], r1[i], r1[j]);
                    emit_clipped(&mut m, &clip, [(p00, a0), (p01, a0), (p11, a1)], color);
                    emit_clipped(&mut m, &clip, [(p00, a0), (p11, a1), (p10, a1)], color);
                }
            }
        }
        m
    }
}

fn shadowable(n: &Node) -> bool {
    draw::is_area(n) && !matches!(n.kind, NodeKind::Sticky { .. })
}

fn push_piece(out: &mut Vec<Piece>, p: Piece) {
    match out.last_mut() {
        Some(l) if l.image == p.image => l.mesh.append(&p.mesh),
        _ => out.push(p),
    }
}

/// All the triangles for one node: outer shadows, fills, inner shadows, then strokes and
/// outline, in paint order.
pub fn node_pieces(tess: &mut Tess, n: &Node, wr: Rect, opacity: f64) -> Vec<Piece> {
    let d = draw::node_draw(n, wr, opacity);
    let shadows: Vec<&Shadow> = n
        .style
        .shadows
        .iter()
        .filter(|s| s.visible && s.color.a > 0)
        .collect();
    let geo = if shadows.is_empty() || !shadowable(n) {
        None
    } else {
        Geo::new(n, wr, tess.tol)
    };
    let Some(geo) = geo else {
        return tess.ops(&d.ops);
    };
    let mut out: Vec<Piece> = Vec::new();
    let add = |out: &mut Vec<Piece>, mesh: Mesh| {
        if !mesh.is_empty() {
            push_piece(out, Piece { image: None, mesh });
        }
    };
    // The first shadow in the list is on top, so draw from the end.
    for sh in shadows.iter().rev().filter(|s| !s.inset) {
        add(&mut out, geo.outer(tess, sh, rgba(sh.color, opacity)));
    }
    for p in tess.ops(&d.ops[..d.fills_end]) {
        push_piece(&mut out, p);
    }
    for sh in shadows.iter().rev().filter(|s| s.inset) {
        add(&mut out, geo.inner(sh, rgba(sh.color, opacity)));
    }
    for p in tess.ops(&d.ops[d.fills_end..]) {
        push_piece(&mut out, p);
    }
    out
}
