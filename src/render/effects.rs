//! Box shadows as geometry. The renderer is one tessellated pass with no offscreen targets,
//! so a Gaussian blur is approximated with rings: the shape's contour is offset to a series
//! of distances and the alpha between neighboring rings follows the blur's error-function
//! profile. Outer shadows are a core fill plus that ring ramp; inner shadows are the same
//! ramp around the shifted, shrunk shape, clipped to the shape's own outline.

use super::draw::{self, rgba};
use super::mesh::{Mesh, Vertex};
use super::shadow_raster::{self, ShadowImage};
use super::tess::{Piece, Tess};
use crate::geom::{Rect, V2, v2};
use crate::model::{Document, FillRule, Node, NodeKind, Paint, Shadow, StrokeAlign};
use crate::vector::VPath;
use i_overlay::core::fill_rule::FillRule as OvFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use std::f64::consts::PI;

/// Ring count across a blur (each side of the edge counts half).
const RING_STEPS: usize = 14;
/// Smallest blur we build rings for; below it the edge is a ~1px feather.
const MIN_BLUR: f64 = 0.5;
/// Most grid cells of a chained drop shadow on the canvas.
const CANVAS_CELLS: usize = 90_000;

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

// ---------------------------------------------------------------------------------- regions

/// A polygon with an alpha attribute per vertex.
type Poly = Vec<(V2, f64)>;

/// Keep the part of a convex polygon on one side of a line (`inside`: behind the outward
/// normal `nrm` at `a`), interpolating the alpha attribute.
fn clip_side(poly: &Poly, a: V2, nrm: V2, inside: bool) -> Poly {
    let sg = if inside { 1.0 } else { -1.0 };
    let dist = |q: V2| sg * (q - a).dot(nrm);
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
    out
}

/// A convex polygon as edges (point, outward normal) plus its bounding box.
struct Convex {
    edges: Vec<(V2, V2)>,
    lo: V2,
    hi: V2,
}

impl Convex {
    fn new(pts: &[V2]) -> Option<Convex> {
        let n = pts.len();
        if n < 3 {
            return None;
        }
        let area: f64 = (0..n).map(|i| cross(pts[i], pts[(i + 1) % n])).sum();
        if area.abs() < 1e-12 {
            return None;
        }
        let sg = area.signum();
        let edges = (0..n)
            .filter_map(|i| {
                let e = pts[(i + 1) % n] - pts[i];
                (e.len() > 1e-12).then(|| (pts[i], v2(e.y, -e.x).normalized() * sg))
            })
            .collect();
        let (mut lo, mut hi) = (pts[0], pts[0]);
        for p in pts {
            lo = v2(lo.x.min(p.x), lo.y.min(p.y));
            hi = v2(hi.x.max(p.x), hi.y.max(p.y));
        }
        Some(Convex { edges, lo, hi })
    }

    fn misses(&self, poly: &Poly) -> bool {
        poly.iter().all(|(q, _)| q.x < self.lo.x)
            || poly.iter().all(|(q, _)| q.x > self.hi.x)
            || poly.iter().all(|(q, _)| q.y < self.lo.y)
            || poly.iter().all(|(q, _)| q.y > self.hi.y)
    }

    fn intersect(&self, poly: Poly) -> Poly {
        let mut poly = poly;
        for (a, nrm) in &self.edges {
            if poly.is_empty() {
                break;
            }
            if poly.iter().all(|(q, _)| (*q - *a).dot(*nrm) <= 1e-9) {
                continue;
            }
            poly = clip_side(&poly, *a, *nrm, true);
        }
        poly
    }

    /// `poly` minus this polygon, as convex pieces.
    fn subtract(&self, poly: Poly) -> Vec<Poly> {
        if self.misses(&poly)
            || self
                .edges
                .iter()
                .any(|(a, nrm)| poly.iter().all(|(q, _)| (*q - *a).dot(*nrm) >= -1e-9))
        {
            return vec![poly];
        }
        let mut out = Vec::new();
        let mut rem = poly;
        for (a, nrm) in &self.edges {
            let o = clip_side(&rem, *a, *nrm, false);
            if o.len() >= 3 {
                out.push(o);
            }
            rem = clip_side(&rem, *a, *nrm, true);
            if rem.len() < 3 {
                break;
            }
        }
        out
    }
}

/// The inside of a shape, as one convex polygon or a set of triangles.
enum Region {
    One(Convex),
    Many(Vec<Convex>),
}

impl Region {
    fn intersect(&self, tri: Poly) -> Vec<Poly> {
        match self {
            Region::One(c) => vec![c.intersect(tri)],
            Region::Many(cs) => cs
                .iter()
                .filter(|c| !c.misses(&tri))
                .map(|c| c.intersect(tri.clone()))
                .collect(),
        }
    }

    fn subtract(&self, tri: Poly) -> Vec<Poly> {
        match self {
            Region::One(c) => c.subtract(tri),
            Region::Many(cs) => {
                let mut frags = vec![tri];
                for c in cs {
                    frags = frags
                        .into_iter()
                        .flat_map(|f| if c.misses(&f) { vec![f] } else { c.subtract(f) })
                        .collect();
                }
                frags
            }
        }
    }
}

fn emit_poly(m: &mut Mesh, poly: &Poly, color: [f32; 4]) {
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

fn inside_poly(poly: &[V2], q: V2) -> bool {
    let n = poly.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

/// Distance from a polygon's area centroid to its edge (the room the ramp has to shrink).
fn part_radius(pts: &[V2]) -> f64 {
    let n = pts.len();
    let (mut a2, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (p, q) = (pts[i], pts[(i + 1) % n]);
        let w = cross(p, q);
        a2 += w;
        cx += (p.x + q.x) * w;
        cy += (p.y + q.y) * w;
    }
    if a2.abs() < 1e-12 {
        return 0.5;
    }
    let c = v2(cx / (3.0 * a2), cy / (3.0 * a2));
    if !inside_poly(pts, c) {
        return 0.5;
    }
    (0..n)
        .map(|i| crate::vector::seg_dist(pts[i], pts[(i + 1) % n], c))
        .fold(f64::INFINITY, f64::min)
        .max(0.5)
}

/// Merge polygons into outlines with holes: each shape is its outer contour then its holes.
fn simplify(polys: &[Vec<V2>], rule: OvFill) -> Vec<Vec<Vec<V2>>> {
    let subj: Vec<Vec<[f64; 2]>> = polys
        .iter()
        .filter(|p| p.len() >= 3)
        .map(|p| p.iter().map(|q| [q.x, q.y]).collect())
        .collect();
    let clip: Vec<Vec<[f64; 2]>> = Vec::new();
    subj.overlay(&clip, OverlayRule::Union, rule)
        .into_iter()
        .map(|s| {
            s.into_iter()
                .map(|c| c.iter().map(|q| v2(q[0], q[1])).collect())
                .collect()
        })
        .collect()
}

fn flat_polys(path: &VPath, tol: f64) -> Vec<Vec<V2>> {
    path.flatten(tol)
        .into_iter()
        .filter(|p| p.closed && p.pts.len() >= 3)
        .map(|p| p.pts)
        .collect()
}

// ---------------------------------------------------------------------------------- shadows

struct Part {
    c: Contour,
    hole: bool,
    /// Room the ramp has to shrink into.
    rad: f64,
    shape: usize,
}

/// One ramp ring: the contour and the alpha it is painted with.
type Ring = (Vec<V2>, f64);

struct Geo {
    parts: Vec<Part>,
    /// Every contour of every shape, for even-odd fills and clipping.
    polys: Vec<Vec<V2>>,
    shapes: usize,
}

impl Geo {
    /// `rect_rad` is the exact inradius for a lone box or ellipse.
    fn from_shapes(shapes: Vec<Vec<Vec<V2>>>, rect_rad: Option<f64>) -> Option<Geo> {
        let mut parts = Vec::new();
        let mut polys = Vec::new();
        let count = shapes.len();
        for (si, sh) in shapes.into_iter().enumerate() {
            for (ci, pts) in sh.into_iter().enumerate() {
                let Some(c) = Contour::new(&pts) else {
                    continue;
                };
                let rad = match rect_rad {
                    Some(r) if count == 1 && ci == 0 => r,
                    _ => part_radius(&pts),
                };
                parts.push(Part {
                    c,
                    hole: ci > 0,
                    rad: rad.max(0.5),
                    shape: si,
                });
                polys.push(pts);
            }
        }
        (!parts.is_empty()).then_some(Geo {
            parts,
            polys,
            shapes: count,
        })
    }

    fn region(&self, tess: &mut Tess) -> Region {
        if self.parts.len() == 1
            && !self.parts[0].hole
            && self.parts[0].c.is_convex()
            && let Some(c) = Convex::new(
                &self.parts[0]
                    .c
                    .slots
                    .iter()
                    .map(|s| s.p)
                    .collect::<Vec<_>>(),
            )
        {
            return Region::One(c);
        }
        let m = tess.fill_contours(&self.polys, [0.0, 0.0, 0.0, 1.0]);
        let tri = m.indices.as_chunks::<3>().0.iter().filter_map(|t| {
            let p = |i: u32| {
                let v = m.vertices[i as usize].pos;
                v2(v[0] as f64, v[1] as f64)
            };
            Convex::new(&[p(t[0]), p(t[1]), p(t[2])])
        });
        Region::Many(tri.collect())
    }

    /// The shape grown by `spread` (negative shrinks), holes shrinking as the shape grows.
    /// None when the shape disappears.
    fn grown(&self, spread: f64) -> Option<Vec<Vec<V2>>> {
        let mut out = Vec::new();
        for p in &self.parts {
            if !p.hole && p.rad + spread <= 0.0 {
                return None;
            }
            let raw = if p.hole { -spread } else { spread };
            out.push(p.c.ring(raw.max(-p.rad * 0.98)));
        }
        Some(out)
    }

    fn steps(&self, blur: f64) -> usize {
        if blur < 2.0 {
            return 4;
        }
        let pts: usize = self.parts.iter().map(|p| p.c.slots.len()).sum();
        RING_STEPS.min((24_000 / pts.max(1)).max(4))
    }

    /// The ramp of one part for an outer shadow: from the solid core (index 0) out to
    /// nothing. Holes ramp the other way, into the hole.
    fn outer_rings(&self, p: &Part, sh: &Shadow, spread: f64, steps: usize) -> Option<Vec<Ring>> {
        let blur = sh.blur.max(MIN_BLUR);
        let v = v2(sh.x, sh.y);
        let h = p.rad + spread;
        if !p.hole && h <= 0.0 {
            return None;
        }
        let amp = if p.hole { 1.0 } else { thin_amp(h, blur) };
        let lim = -p.rad * 0.98;
        Some(
            (0..=steps)
                .map(|k| {
                    let s = -1.0 + 2.0 * k as f64 / steps as f64;
                    let raw = spread + s * blur;
                    let x = (if p.hole { -raw } else { raw }).max(lim);
                    let d = if p.hole { -x } else { x };
                    let ring: Vec<V2> = p.c.ring(x).into_iter().map(|q| q + v).collect();
                    (ring, amp * profile(d - spread, blur))
                })
                .collect(),
        )
    }

    fn outer(
        &self,
        tess: &mut Tess,
        sh: &Shadow,
        color: [f32; 4],
        spread: f64,
        cutout: Option<&Region>,
    ) -> Mesh {
        let mut m = Mesh::default();
        let blur = sh.blur.max(MIN_BLUR);
        let steps = self.steps(blur);
        let ramps: Vec<Option<Vec<Ring>>> = self
            .parts
            .iter()
            .map(|p| self.outer_rings(p, sh, spread, steps))
            .collect();
        let add_tri = |m: &mut Mesh, tri: Poly| match cutout {
            Some(r) => {
                for f in r.subtract(tri) {
                    emit_poly(m, &f, color);
                }
            }
            None => emit_poly(m, &tri, color),
        };
        // Solid cores, one fill per shape (outer ring minus its holes).
        for si in 0..self.shapes {
            let mut core = Vec::new();
            let mut alpha = 0.0;
            for (p, r) in self.parts.iter().zip(&ramps) {
                if p.shape != si {
                    continue;
                }
                if let Some(r) = r {
                    core.push(r[0].0.clone());
                    if !p.hole {
                        alpha = r[0].1;
                    }
                }
            }
            let cm = tess.fill_contours(
                &core,
                [color[0], color[1], color[2], color[3] * alpha as f32],
            );
            if cutout.is_none() {
                m.append(&cm);
            } else {
                for t in cm.indices.as_chunks::<3>().0.iter() {
                    let tri: Poly = t
                        .iter()
                        .map(|i| {
                            let v = cm.vertices[*i as usize];
                            (v2(v.pos[0] as f64, v.pos[1] as f64), 1.0)
                        })
                        .collect();
                    // The core alpha is already in the color.
                    let mut tm = Mesh::default();
                    for f in match cutout {
                        Some(r) => r.subtract(tri),
                        None => vec![],
                    } {
                        emit_poly(
                            &mut tm,
                            &f,
                            [color[0], color[1], color[2], color[3] * alpha as f32],
                        );
                    }
                    m.append(&tm);
                }
            }
        }
        for r in ramps.iter().flatten() {
            for w in r.windows(2) {
                if cutout.is_none() {
                    stitch(&mut m, &w[0].0, w[0].1, &w[1].0, w[1].1, color);
                    continue;
                }
                let (r0, a0, r1, a1) = (&w[0].0, w[0].1, &w[1].0, w[1].1);
                let n = r0.len();
                if n < 3 || r1.len() != n {
                    continue;
                }
                for i in 0..n {
                    let j = (i + 1) % n;
                    add_tri(&mut m, vec![(r0[i], a0), (r0[j], a0), (r1[j], a1)]);
                    add_tri(&mut m, vec![(r0[i], a0), (r1[j], a1), (r1[i], a1)]);
                }
            }
        }
        m
    }

    /// Inner-shadow ramp for one part: from unshadowed (index 0) to fully shadowed beyond.
    fn inner_rings(&self, p: &Part, sh: &Shadow, steps: usize) -> Vec<Ring> {
        let blur = sh.blur.max(MIN_BLUR);
        let v = v2(sh.x, sh.y);
        let h = p.rad - sh.spread;
        let amp = if p.hole { 1.0 } else { thin_amp(h, blur) };
        let lim = -p.rad * 0.98;
        let mut rings: Vec<Ring> = (0..=steps)
            .map(|k| {
                let s = -1.0 + 2.0 * k as f64 / steps as f64;
                let raw = -sh.spread + s * blur;
                let x = (if p.hole { -raw } else { raw }).max(lim);
                let d = if p.hole { -x } else { x };
                let ring: Vec<V2> = p.c.ring(x).into_iter().map(|q| q + v).collect();
                (ring, 1.0 - amp * profile(d + sh.spread, blur))
            })
            .collect();
        // Past the last ring everything is fully shadowed, out beyond the shape.
        let far = (v.len() + 1.0).max(blur - sh.spread + 1.0);
        let x = if p.hole { -far } else { far }.max(lim);
        rings.push((p.c.ring(x).into_iter().map(|q| q + v).collect(), 1.0));
        rings
    }

    fn inner(&self, tess: &mut Tess, sh: &Shadow, color: [f32; 4], region: &Region) -> Mesh {
        let mut m = Mesh::default();
        let blur = sh.blur.max(MIN_BLUR);
        if self
            .parts
            .iter()
            .any(|p| !p.hole && p.rad - sh.spread <= 0.0)
        {
            // The shifted shape has vanished: everything inside is shadow.
            return tess.fill_contours(&self.polys, color);
        }
        let steps = self.steps(blur);
        for p in &self.parts {
            let rings = self.inner_rings(p, sh, steps);
            for w in rings.windows(2) {
                let (r0, a0, r1, a1) = (&w[0].0, w[0].1, &w[1].0, w[1].1);
                let n = r0.len();
                if n < 3 || r1.len() != n {
                    continue;
                }
                for i in 0..n {
                    let j = (i + 1) % n;
                    let quads = [
                        vec![(r0[i], a0), (r0[j], a0), (r1[j], a1)],
                        vec![(r0[i], a0), (r1[j], a1), (r1[i], a1)],
                    ];
                    for tri in quads {
                        for f in region.intersect(tri) {
                            emit_poly(&mut m, &f, color);
                        }
                    }
                }
            }
        }
        m
    }
}

/// Geometry a box shadow is cast from: the node's shape, or its box for text and groups.
fn box_geo(n: &Node, wr: Rect, tol: f64) -> Option<Geo> {
    let path = draw::shadow_path(n, wr)?;
    let rule = match n.kind {
        NodeKind::Path {
            fill_rule: FillRule::EvenOdd,
            ..
        } => OvFill::EvenOdd,
        _ => OvFill::NonZero,
    };
    let shapes = simplify(&flat_polys(&path, tol), rule);
    let rect_rad = matches!(
        n.kind,
        NodeKind::Frame { .. } | NodeKind::Rect | NodeKind::Ellipse
    )
    .then(|| wr.w.min(wr.h) * 0.5);
    Geo::from_shapes(shapes, rect_rad)
}

fn has_fill(n: &Node) -> bool {
    n.style.fills.iter().any(|p| match p {
        Paint::Solid { color } => color.a > 0,
        _ => true,
    })
}

/// Glyph outlines and shape areas a node draws, merged into oriented contours.
fn own_content(n: &Node, wr: Rect, tol: f64, out: &mut Vec<Vec<V2>>) {
    let mut polys: Vec<Vec<V2>> = Vec::new();
    let mut rule = OvFill::NonZero;
    if n.kind.text().is_some()
        && let Some(l) = crate::text::layout_node(n)
    {
        let o = wr.min() + crate::text::text_offset(n);
        for g in &l.glyphs {
            let p = crate::text::glyph_path(g.face, g.gid, o + v2(g.x, g.baseline), g.size);
            polys.extend(flat_polys(&p, tol));
        }
    }
    match &n.kind {
        NodeKind::Group | NodeKind::Text { .. } | NodeKind::Line { .. } => {}
        NodeKind::Connector { .. } => {}
        NodeKind::Stroke { .. } => {
            if let Some(p) = draw::shape_path(n, wr) {
                polys.extend(flat_polys(&p, tol));
            }
        }
        NodeKind::Sticky { .. } => {
            if let Some(p) = draw::shape_path(n, wr) {
                polys.extend(flat_polys(&p, tol));
            }
        }
        _ if draw::is_area(n) => {
            if matches!(
                n.kind,
                NodeKind::Path {
                    fill_rule: FillRule::EvenOdd,
                    ..
                }
            ) {
                rule = OvFill::EvenOdd;
            }
            let w = n.style.stroke_width;
            let stroked = n.style.stroke.is_some_and(|c| c.a > 0) && w > 0.0;
            let filled = has_fill(n);
            if stroked {
                let (d_out, d_in) = match n.style.stroke_align {
                    StrokeAlign::Inside => (0.0, -w),
                    StrokeAlign::Center => (w * 0.5, -w * 0.5),
                    StrokeAlign::Outside => (w, 0.0),
                };
                if let Some(o) = draw::offset_shape(n, wr, d_out) {
                    polys.extend(flat_polys(&o, tol));
                }
                if !filled && let Some(i) = draw::offset_shape(n, wr, d_in) {
                    // The inside of the border is empty: a hole.
                    let mut hole = flat_polys(&i, tol);
                    hole.iter_mut().for_each(|h| h.reverse());
                    polys.extend(hole);
                }
            } else if filled && let Some(p) = draw::shape_path(n, wr) {
                polys.extend(flat_polys(&p, tol));
            }
        }
        _ => {}
    }
    for s in simplify(&polys, rule) {
        out.extend(s);
    }
}

/// `subject` contours cut to the inside of `clip` contours.
fn intersect(subject: &[Vec<V2>], clip: &[Vec<V2>]) -> Vec<Vec<V2>> {
    let to = |p: &Vec<V2>| -> Vec<[f64; 2]> { p.iter().map(|q| [q.x, q.y]).collect() };
    let subj: Vec<Vec<[f64; 2]>> = subject.iter().filter(|p| p.len() >= 3).map(to).collect();
    let clp: Vec<Vec<[f64; 2]>> = clip.iter().filter(|p| p.len() >= 3).map(to).collect();
    subj.overlay(&clp, OverlayRule::Intersect, OvFill::NonZero)
        .into_iter()
        .flatten()
        .map(|c| c.iter().map(|q| v2(q[0], q[1])).collect())
        .collect()
}

/// What the node and its visible descendants draw. A clipping frame cuts its children to its
/// own shape, so a shadow cast from the frame doesn't follow what is clipped away.
fn content_polys(doc: Option<&Document>, n: &Node, wr: Rect, tol: f64, out: &mut Vec<Vec<V2>>) {
    own_content(n, wr, tol, out);
    let Some(doc) = doc else { return };
    let clip = matches!(n.kind, NodeKind::Frame { clip: true });
    let mut kids = Vec::new();
    for c in &n.children {
        if let Some(ch) = doc.get(*c).filter(|c| c.visible) {
            let dest = if clip { &mut kids } else { &mut *out };
            content_polys(Some(doc), ch, ch.rect.translate(wr.min()), tol, dest);
        }
    }
    if clip {
        let shape = draw::shape_path(n, wr)
            .map(|p| flat_polys(&p, tol))
            .unwrap_or_default();
        out.extend(intersect(&kids, &shape));
    }
}

/// Geometry a drop shadow is cast from: everything the node draws, children included.
fn drop_geo(doc: Option<&Document>, n: &Node, wr: Rect, tol: f64) -> Option<Geo> {
    let mut all = Vec::new();
    content_polys(doc, n, wr, tol, &mut all);
    Geo::from_shapes(simplify(&all, OvFill::NonZero), None)
}

/// How opaque the drawn content is: a drop shadow follows the alpha it casts from.
fn drop_alpha(n: &Node) -> f64 {
    if !n.children.is_empty() || n.style.fills.is_empty() {
        return 1.0;
    }
    n.style
        .fills
        .iter()
        .map(|p| match p {
            Paint::Solid { color } => color.a as f64 / 255.0,
            _ => 1.0,
        })
        .fold(0.0, f64::max)
}

/// Whether anything visible casts or receives a shadow on this node.
pub fn has_shadows(n: &Node) -> bool {
    n.style.shadows.iter().any(|s| s.visible && s.color.a > 0)
}

/// Whether the node casts a visible drop shadow.
fn has_drop_shadows(n: &Node) -> bool {
    n.style
        .shadows
        .iter()
        .any(|s| s.visible && s.drop && !s.inset && s.color.a > 0)
}

/// Descendants a drop shadow depends on, for cache invalidation.
pub fn drop_deps(doc: &Document, n: &Node) -> Vec<Node> {
    let mut out = Vec::new();
    if has_drop_shadows(n) {
        let mut stack = n.children.clone();
        while let Some(id) = stack.pop() {
            if let Some(c) = doc.get(id) {
                out.push(c.clone());
                stack.extend(c.children.iter().copied());
            }
        }
    }
    out
}

/// All the triangles for one node: outer shadows, fills, inner shadows, then strokes and
/// outline, in paint order.
pub fn node_pieces(tess: &mut Tess, n: &Node, wr: Rect, opacity: f64) -> Vec<Piece> {
    node_pieces_in(tess, None, n, wr, opacity)
}

/// Like `node_pieces`, with the document so a drop shadow can follow the node's children.
pub fn node_pieces_in(
    tess: &mut Tess,
    doc: Option<&Document>,
    n: &Node,
    wr: Rect,
    opacity: f64,
) -> Vec<Piece> {
    let d = draw::node_draw(n, wr, opacity);
    let shadows: Vec<&Shadow> = n
        .style
        .shadows
        .iter()
        .filter(|s| s.visible && s.color.a > 0)
        .collect();
    if shadows.is_empty() {
        return tess.ops(&d.ops);
    }
    let outer_drop: Vec<&Shadow> = shadows
        .iter()
        .copied()
        .filter(|s| !s.inset && s.drop)
        .collect();
    let has_inner = shadows.iter().any(|s| s.inset);
    let has_box = shadows.iter().any(|s| !s.inset && !s.drop);
    let box_geo = (has_inner || has_box)
        .then(|| box_geo(n, wr, tess.tol))
        .flatten();
    let drop_geo = (!outer_drop.is_empty())
        .then(|| drop_geo(doc, n, wr, tess.tol))
        .flatten();
    let region = box_geo.as_ref().map(|g| g.region(tess));
    let mut out: Vec<Piece> = Vec::new();
    let add = |out: &mut Vec<Piece>, mesh: Mesh| {
        if !mesh.is_empty() {
            push_piece(out, Piece { image: None, mesh });
        }
    };
    // Drop shadows go under everything the layer draws, box shadows included. The first
    // shadow in the list is on top, so draw from the end.
    if let Some(g) = &drop_geo {
        if outer_drop.len() == 1 {
            let sh = outer_drop[0];
            let c = rgba(sh.color, opacity * drop_alpha(n));
            add(&mut out, g.outer(tess, sh, c, 0.0, None));
        } else {
            // Each one is cast from the layer plus the ones before it.
            let cell = shadow_raster::cell_for(&outer_drop, tess.tol / 0.15);
            let images = shadow_raster::cast_chain(
                &g.polys,
                drop_alpha(n),
                &outer_drop,
                opacity,
                cell,
                CANVAS_CELLS,
            );
            for img in images.iter().rev() {
                add(&mut out, img.mesh());
            }
        }
    }
    for sh in shadows.iter().rev().filter(|s| !s.inset && !s.drop) {
        if let (Some(g), Some(r)) = (&box_geo, &region) {
            add(
                &mut out,
                g.outer(tess, sh, rgba(sh.color, opacity), sh.spread, Some(r)),
            );
        }
    }
    for p in tess.ops(&d.ops[..d.fills_end]) {
        push_piece(&mut out, p);
    }
    for sh in shadows.iter().rev().filter(|s| s.inset) {
        if let (Some(g), Some(r)) = (&box_geo, &region) {
            add(&mut out, g.inner(tess, sh, rgba(sh.color, opacity), r));
        }
    }
    for p in tess.ops(&d.ops[d.fills_end..]) {
        push_piece(&mut out, p);
    }
    out
}

/// A frame's outline, which paints above its children.
pub fn outline_pieces(tess: &mut Tess, n: &Node, wr: Rect, opacity: f64) -> Vec<Piece> {
    if !draw::outline_after_children(n) {
        return Vec::new();
    }
    tess.ops(&draw::outline_draw(n, wr, opacity))
}

fn push_piece(out: &mut Vec<Piece>, p: Piece) {
    match out.last_mut() {
        Some(l) if l.image == p.image => l.mesh.append(&p.mesh),
        _ => out.push(p),
    }
}

// ---------------------------------------------------------------------------------- PDF

/// A shadow as nested flat layers, for backends with no blur (PDF).
pub struct ShadowLayers {
    pub inset: bool,
    /// Box outer shadows are cut out of this shape, inner shadows clipped to it.
    pub shape: Option<VPath>,
    /// Even-odd contours with the color to fill them with, largest area first.
    pub layers: Vec<(Vec<Vec<V2>>, [f32; 4])>,
}

/// Turn cumulative alphas (largest area first) into the per-layer alphas that produce them.
fn stack(levels: Vec<(Vec<Vec<V2>>, f64)>, color: [f32; 4]) -> Vec<(Vec<Vec<V2>>, [f32; 4])> {
    let mut prev = 0.0f64;
    let mut out = Vec::new();
    for (c, t) in levels {
        let t = (t * color[3] as f64).clamp(0.0, 0.995);
        if t <= prev + 1e-4 || c.is_empty() {
            continue;
        }
        let a = 1.0 - (1.0 - t) / (1.0 - prev);
        out.push((c, [color[0], color[1], color[2], a as f32]));
        prev = t;
    }
    out
}

/// Most grid cells of a blurred shadow image in a PDF.
const PDF_CELLS: usize = 1_500_000;

/// An outer shadow for the PDF.
pub enum PdfOuter {
    /// A blurred shadow as an RGBA image. Box shadows are cut out of `cut`, the box.
    Image {
        img: ShadowImage,
        cut: Option<VPath>,
    },
    /// A shadow with no blur: one flat fill.
    Layers(ShadowLayers),
}

/// The outer shadows (in paint order, drop shadows first) and inner shadows of a node. Blurred
/// outer shadows are images; inner shadows are flat layers.
pub fn pdf_shadows(
    doc: Option<&Document>,
    n: &Node,
    wr: Rect,
    opacity: f64,
    tol: f64,
) -> (Vec<PdfOuter>, Vec<ShadowLayers>) {
    let (mut outer, mut inner) = (Vec::new(), Vec::new());
    let shadows: Vec<&Shadow> = n
        .style
        .shadows
        .iter()
        .filter(|s| s.visible && s.color.a > 0)
        .collect();
    if shadows.is_empty() {
        return (outer, inner);
    }
    let flat = |sh: &Shadow| sh.blur < 0.25;
    let box_geo = box_geo(n, wr, tol);
    let cut = draw::shadow_path(n, wr);
    let outer_drop: Vec<&Shadow> = shadows
        .iter()
        .copied()
        .filter(|s| !s.inset && s.drop)
        .collect();
    if !outer_drop.is_empty()
        && let Some(g) = drop_geo(doc, n, wr, tol)
    {
        if outer_drop.len() == 1 && flat(outer_drop[0]) {
            let sh = outer_drop[0];
            let at = v2(sh.x, sh.y);
            outer.push(PdfOuter::Layers(ShadowLayers {
                inset: false,
                shape: None,
                layers: vec![(
                    g.polys
                        .iter()
                        .map(|p| p.iter().map(|q| *q + at).collect())
                        .collect(),
                    rgba(sh.color, opacity * drop_alpha(n)),
                )],
            }));
        } else {
            let cell = shadow_raster::cell_for(&outer_drop, 0.5);
            let images = shadow_raster::cast_chain(
                &g.polys,
                drop_alpha(n),
                &outer_drop,
                opacity,
                cell,
                PDF_CELLS,
            );
            // The first shadow is the one nearest the layer: paint it last.
            for img in images.into_iter().rev() {
                outer.push(PdfOuter::Image { img, cut: None });
            }
        }
    }
    for sh in shadows.iter().rev().filter(|s| !s.inset && !s.drop) {
        let Some(polys) = box_geo.as_ref().and_then(|g| g.grown(sh.spread)) else {
            continue;
        };
        if flat(sh) {
            let at = v2(sh.x, sh.y);
            outer.push(PdfOuter::Layers(ShadowLayers {
                inset: false,
                shape: cut.clone(),
                layers: vec![(
                    polys
                        .iter()
                        .map(|p| p.iter().map(|q| *q + at).collect())
                        .collect(),
                    rgba(sh.color, opacity),
                )],
            }));
        } else {
            let cell = shadow_raster::cell_for(&[*sh], 0.5);
            for img in shadow_raster::cast_chain(&polys, 1.0, &[*sh], opacity, cell, PDF_CELLS) {
                outer.push(PdfOuter::Image {
                    img,
                    cut: cut.clone(),
                });
            }
        }
    }
    for sh in shadows.iter().rev().filter(|s| s.inset) {
        let blur = sh.blur.max(MIN_BLUR);
        if let Some(g) = &box_geo {
            let steps = 24;
            let color = rgba(sh.color, opacity);
            let reach = blur + sh.x.abs().max(sh.y.abs()) + sh.spread.abs() + 4.0;
            let r = wr.inflate(reach + wr.w.max(wr.h));
            let big = vec![
                v2(r.x, r.y),
                v2(r.right(), r.y),
                v2(r.right(), r.bottom()),
                v2(r.x, r.bottom()),
            ];
            let mut levels = Vec::new();
            if g.parts.iter().any(|p| !p.hole && p.rad - sh.spread <= 0.0) {
                levels.push((vec![big.clone()], 1.0));
            } else {
                let ramps: Vec<Vec<Ring>> = g
                    .parts
                    .iter()
                    .map(|p| g.inner_rings(p, sh, steps))
                    .collect();
                // Ring k's complement holds the band out to ring k + 1.
                for kx in 0..=steps {
                    let mut contours = vec![big.clone()];
                    contours.extend(ramps.iter().map(|r| r[kx].0.clone()));
                    let t = (ramps[0][kx].1 + ramps[0][kx + 1].1) * 0.5;
                    levels.push((contours, if kx == steps { ramps[0][kx + 1].1 } else { t }));
                }
            }
            inner.push(ShadowLayers {
                inset: true,
                shape: cut.clone(),
                layers: stack(levels, color),
            });
        }
    }
    (outer, inner)
}
