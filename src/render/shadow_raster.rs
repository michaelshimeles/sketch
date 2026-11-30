//! Shadows as blurred alpha images, for the cases the ring meshes in `effects.rs` cannot
//! express: a chain of drop shadows, where each is cast from the layer plus the shadows before
//! it (CSS `filter: drop-shadow(a) drop-shadow(b)`), and the PDF export, which has no blur.
//!
//! The shape is rasterized to an alpha grid with tiny-skia, shifted and blurred with a true
//! Gaussian (sigma = blur / 2, like CSS), and composited into the next link of the chain.

use super::mesh::{Mesh, Vertex};
use crate::geom::{Rect, V2, v2};
use crate::model::Shadow;
use resvg::tiny_skia;

/// One blurred shadow: `alpha` is the final alpha of each cell of a `w` by `h` grid covering
/// `rect`, with the shadow's color and the layer's opacity already applied.
pub struct ShadowImage {
    pub rect: Rect,
    pub w: usize,
    pub h: usize,
    pub color: [f32; 3],
    pub alpha: Vec<f32>,
}

impl ShadowImage {
    /// A mesh whose vertices sit at the cell centers and carry the alpha, so the GPU
    /// interpolates it smoothly. Cells with no shadow in any corner are left out.
    pub fn mesh(&self) -> Mesh {
        let mut m = Mesh::default();
        if self.w < 2 || self.h < 2 {
            return m;
        }
        let (cw, ch) = (self.rect.w / self.w as f64, self.rect.h / self.h as f64);
        m.vertices = (0..self.h)
            .flat_map(|j| (0..self.w).map(move |i| (i, j)))
            .map(|(i, j)| {
                let p = v2(
                    self.rect.x + (i as f64 + 0.5) * cw,
                    self.rect.y + (j as f64 + 0.5) * ch,
                );
                Vertex::solid(
                    [p.x as f32, p.y as f32],
                    [
                        self.color[0],
                        self.color[1],
                        self.color[2],
                        self.alpha[j * self.w + i],
                    ],
                )
            })
            .collect();
        let at = |i: usize, j: usize| self.alpha[j * self.w + i];
        for j in 0..self.h - 1 {
            for i in 0..self.w - 1 {
                if at(i, j)
                    .max(at(i + 1, j))
                    .max(at(i, j + 1))
                    .max(at(i + 1, j + 1))
                    < 1.0 / 512.0
                {
                    continue;
                }
                let a = (j * self.w + i) as u32;
                let b = a + 1;
                let c = a + self.w as u32;
                let d = c + 1;
                m.indices.extend([a, b, d, a, d, c]);
            }
        }
        m
    }

    /// The alpha as bytes, for an image soft mask.
    pub fn alpha_bytes(&self) -> Vec<u8> {
        self.alpha
            .iter()
            .map(|a| (a.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect()
    }
}

/// Alpha grid of the even-odd fill of `polys`, `w` by `h` cells of `cell` world units from
/// `origin`.
fn coverage(polys: &[Vec<V2>], origin: V2, cell: f64, w: usize, h: usize) -> Vec<f32> {
    let mut pb = tiny_skia::PathBuilder::new();
    for poly in polys.iter().filter(|p| p.len() >= 3) {
        for (k, p) in poly.iter().enumerate() {
            let (x, y) = (
                ((p.x - origin.x) / cell) as f32,
                ((p.y - origin.y) / cell) as f32,
            );
            if k == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        pb.close();
    }
    let (Some(path), Some(mut pm)) = (pb.finish(), tiny_skia::Pixmap::new(w as u32, h as u32))
    else {
        return vec![0.0; w * h];
    };
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    pm.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::EvenOdd,
        tiny_skia::Transform::identity(),
        None,
    );
    pm.data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3] as f32 / 255.0)
        .collect()
}

/// `src` moved by `(dx, dy)` cells, with bilinear sampling for fractions.
fn shift(src: &[f32], w: usize, h: usize, dx: f64, dy: f64) -> Vec<f32> {
    let at = |x: i64, y: i64| -> f32 {
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
            0.0
        } else {
            src[y as usize * w + x as usize]
        }
    };
    let (ix, iy) = (dx.floor(), dy.floor());
    let (fx, fy) = ((dx - ix) as f32, (dy - iy) as f32);
    let (ix, iy) = (ix as i64, iy as i64);
    let mut out = vec![0.0; w * h];
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            // out(x, y) = src(x - dx, y - dy)
            let (sx, sy) = (x - ix, y - iy);
            let v = at(sx, sy) * (1.0 - fx) * (1.0 - fy)
                + at(sx - 1, sy) * fx * (1.0 - fy)
                + at(sx, sy - 1) * (1.0 - fx) * fy
                + at(sx - 1, sy - 1) * fx * fy;
            out[y as usize * w + x as usize] = v;
        }
    }
    out
}

/// Separable Gaussian blur with `sigma` in cells; the outside counts as empty.
fn blur(src: &mut [f32], w: usize, h: usize, sigma: f64) {
    if sigma < 0.25 {
        return;
    }
    let r = (sigma * 3.0).ceil() as i64;
    let mut k: Vec<f32> = (-r..=r)
        .map(|i| (-((i * i) as f64) / (2.0 * sigma * sigma)).exp() as f32)
        .collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w as i64 {
            let mut acc = 0.0;
            for (t, kv) in k.iter().enumerate() {
                let sx = x + t as i64 - r;
                if sx >= 0 && sx < w as i64 {
                    acc += src[y * w + sx as usize] * kv;
                }
            }
            tmp[y * w + x as usize] = acc;
        }
    }
    for y in 0..h as i64 {
        for x in 0..w {
            let mut acc = 0.0;
            for (t, kv) in k.iter().enumerate() {
                let sy = y + t as i64 - r;
                if sy >= 0 && sy < h as i64 {
                    acc += tmp[sy as usize * w + x] * kv;
                }
            }
            src[y as usize * w + x] = acc;
        }
    }
}

/// The cell size that resolves a blur well: a fraction of its smallest sigma, kept between
/// half and twice `pixel` (the size of a device pixel in world units).
pub fn cell_for(shadows: &[&Shadow], pixel: f64) -> f64 {
    let sigma = shadows
        .iter()
        .map(|s| s.blur.max(0.0) * 0.5)
        .fold(f64::INFINITY, f64::min);
    (sigma / 2.5).clamp(pixel * 0.5, pixel * 2.0)
}

/// Cast `shadows` in CSS order from the shape `polys` (even-odd contours) with alpha
/// `base_alpha`: the first is cast from the layer, the next from the layer plus the first,
/// and so on. Returns one image per shadow in the same order; the first is the one nearest
/// the layer, so paint them in reverse. `opacity` scales every shadow. Spread is ignored.
/// Cells are about `cell` world units, grown so the grid has at most `max_cells`.
pub fn cast_chain(
    polys: &[Vec<V2>],
    base_alpha: f64,
    shadows: &[&Shadow],
    opacity: f64,
    cell: f64,
    max_cells: usize,
) -> Vec<ShadowImage> {
    let pts = polys.iter().flatten();
    let (mut lo, mut hi) = (
        v2(f64::INFINITY, f64::INFINITY),
        v2(f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for p in pts {
        lo = v2(lo.x.min(p.x), lo.y.min(p.y));
        hi = v2(hi.x.max(p.x), hi.y.max(p.y));
    }
    if shadows.is_empty() || !(lo.x.is_finite() && hi.x.is_finite()) {
        return Vec::new();
    }
    // Room for every shift and blur in the chain.
    let reach: f64 = shadows
        .iter()
        .map(|s| s.x.abs().max(s.y.abs()) + s.blur.max(0.0) * 1.5)
        .sum::<f64>()
        + 2.0 * cell;
    let bounds = Rect::from_points(lo, hi).inflate(reach);
    let mut cell = cell.max(1e-3);
    let cells = |c: f64| ((bounds.w / c).ceil() * (bounds.h / c).ceil()).max(1.0);
    if cells(cell) > max_cells as f64 {
        cell *= (cells(cell) / max_cells as f64).sqrt();
    }
    let (w, h) = (
        (bounds.w / cell).ceil().max(1.0) as usize,
        (bounds.h / cell).ceil().max(1.0) as usize,
    );
    let rect = Rect::new(bounds.x, bounds.y, w as f64 * cell, h as f64 * cell);
    let mut cur: Vec<f32> = coverage(polys, rect.min(), cell, w, h)
        .into_iter()
        .map(|a| a * base_alpha as f32)
        .collect();
    let mut out = Vec::with_capacity(shadows.len());
    for sh in shadows {
        let mut cast = shift(&cur, w, h, sh.x / cell, sh.y / cell);
        blur(&mut cast, w, h, sh.blur.max(0.0) * 0.5 / cell);
        let ca = sh.color.a as f32 / 255.0;
        cast.iter_mut().for_each(|a| *a *= ca);
        // The next shadow is cast from the layer with this one underneath.
        for (c, s) in cur.iter_mut().zip(&cast) {
            *c = *c + *s - *c * *s;
        }
        let k = opacity as f32;
        out.push(ShadowImage {
            rect,
            w,
            h,
            color: [
                sh.color.r as f32 / 255.0,
                sh.color.g as f32 / 255.0,
                sh.color.b as f32 / 255.0,
            ],
            alpha: cast.into_iter().map(|a| (a * k).clamp(0.0, 1.0)).collect(),
        });
    }
    out
}
