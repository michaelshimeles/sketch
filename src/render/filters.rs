//! CSS filter effects (`filter` and `backdrop-filter`): the color matrices from the Filter
//! Effects spec, the blur sigma, and the offscreen passes that apply a filter list to a texture.
//!
//! A layer with visible filters renders into its own texture (see `gpu.rs`). The passes here
//! then run over that texture: a separable Gaussian for blur, one affine color pass for each of
//! the other seven functions. Backdrop filters run the same passes over what is already drawn.

use super::mesh::Mesh;
use crate::geom::Rect;
use crate::model::{BlendMode, Filter, FilterKind};
use std::sync::Arc;
use wgpu::util::DeviceExt;

/// The visible filters of a list, in order.
pub fn visible(filters: &[Filter]) -> Vec<Filter> {
    filters.iter().copied().filter(|f| f.visible).collect()
}

/// How far (px, before zoom) the visible filters smear a layer beyond its box: three sigmas
/// of every blur.
pub fn reach(filters: &[Filter]) -> f64 {
    filters
        .iter()
        .filter(|f| f.visible && f.kind == FilterKind::Blur)
        .map(|f| f.value.max(0.0) * 1.5)
        .sum()
}

/// The blur's Gaussian sigma in device px: half the CSS radius, at the canvas zoom and the
/// device scale.
pub fn sigma_px(value: f64, zoom: f64, scale: f64) -> f32 {
    (value.max(0.0) * 0.5 * zoom * scale) as f32
}

/// A 4x5 row-major color matrix (rows R, G, B, A; the fifth column is the offset), applied to
/// straight (unpremultiplied) 0..1 color. None for blur.
pub fn color_matrix(kind: FilterKind, value: f64) -> Option<[f32; 20]> {
    let v = value as f32;
    let (rows, off): ([[f32; 3]; 3], [f32; 3]) = match kind {
        FilterKind::Blur => return None,
        FilterKind::Brightness => {
            let b = v.max(0.0) / 100.0;
            ([[b, 0.0, 0.0], [0.0, b, 0.0], [0.0, 0.0, b]], [0.0; 3])
        }
        FilterKind::Contrast => {
            let c = v.max(0.0) / 100.0;
            let o = 0.5 - 0.5 * c;
            ([[c, 0.0, 0.0], [0.0, c, 0.0], [0.0, 0.0, c]], [o; 3])
        }
        FilterKind::Invert => {
            let a = (v / 100.0).clamp(0.0, 1.0);
            let k = 1.0 - 2.0 * a;
            ([[k, 0.0, 0.0], [0.0, k, 0.0], [0.0, 0.0, k]], [a; 3])
        }
        FilterKind::Grayscale => {
            let s = 1.0 - (v / 100.0).clamp(0.0, 1.0);
            (
                [
                    [
                        0.2126 + 0.7874 * s,
                        0.7152 - 0.7152 * s,
                        0.0722 - 0.0722 * s,
                    ],
                    [
                        0.2126 - 0.2126 * s,
                        0.7152 + 0.2848 * s,
                        0.0722 - 0.0722 * s,
                    ],
                    [
                        0.2126 - 0.2126 * s,
                        0.7152 - 0.7152 * s,
                        0.0722 + 0.9278 * s,
                    ],
                ],
                [0.0; 3],
            )
        }
        FilterKind::Sepia => {
            let s = 1.0 - (v / 100.0).clamp(0.0, 1.0);
            (
                [
                    [0.393 + 0.607 * s, 0.769 - 0.769 * s, 0.189 - 0.189 * s],
                    [0.349 - 0.349 * s, 0.686 + 0.314 * s, 0.168 - 0.168 * s],
                    [0.272 - 0.272 * s, 0.534 - 0.534 * s, 0.131 + 0.869 * s],
                ],
                [0.0; 3],
            )
        }
        FilterKind::Saturate => {
            let s = v.max(0.0) / 100.0;
            (
                [
                    [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
                    [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
                    [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
                ],
                [0.0; 3],
            )
        }
        FilterKind::HueRotate => {
            let (sin, cos) = v.to_radians().sin_cos();
            (
                [
                    [
                        0.213 + cos * 0.787 - sin * 0.213,
                        0.715 - cos * 0.715 - sin * 0.715,
                        0.072 - cos * 0.072 + sin * 0.928,
                    ],
                    [
                        0.213 - cos * 0.213 + sin * 0.143,
                        0.715 + cos * 0.285 + sin * 0.140,
                        0.072 - cos * 0.072 - sin * 0.283,
                    ],
                    [
                        0.213 - cos * 0.213 - sin * 0.787,
                        0.715 - cos * 0.715 + sin * 0.715,
                        0.072 + cos * 0.928 + sin * 0.072,
                    ],
                ],
                [0.0; 3],
            )
        }
    };
    let mut m = [0.0; 20];
    for r in 0..3 {
        m[r * 5..r * 5 + 3].copy_from_slice(&rows[r]);
        m[r * 5 + 4] = off[r];
    }
    m[18] = 1.0;
    Some(m)
}

/// Apply a [`color_matrix`] to a straight RGBA color (0..1), clamping like CSS does after each
/// function. The CPU twin of the color shader, for tests.
pub fn apply_matrix(m: &[f32; 20], c: [f32; 4]) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (r, o) in out.iter_mut().enumerate() {
        let row = &m[r * 5..r * 5 + 5];
        *o = (row[0] * c[0] + row[1] * c[1] + row[2] * c[2] + row[3] * c[3] + row[4])
            .clamp(0.0, 1.0);
    }
    out
}

/// A layer that renders through offscreen passes: its filters, and the backdrop filters that
/// run first on what is already drawn under its shape.
#[derive(Debug)]
pub struct Scope {
    /// Visible `filter` functions.
    pub filters: Vec<Filter>,
    /// Visible `backdrop-filter` functions.
    pub backdrop: Vec<Filter>,
    /// The layer's shape (world space), where the filtered backdrop is drawn.
    pub mask: Mesh,
    pub blend: BlendMode,
    /// World clip of the enclosing frames.
    pub clip: Option<Rect>,
    /// The layer's own opacity, applied when its filtered result composites (as in CSS). 1 when
    /// the layer has no `filter`: then the opacity stays in its triangles.
    pub opacity: f64,
    /// World bounds of the layer and its descendants grown by the `filter` reach. None when the
    /// layer has no `filter` or draws nothing.
    pub bounds: Option<Rect>,
    /// World bounds of `mask`, for the backdrop passes.
    pub mask_bounds: Option<Rect>,
}

/// World bounds of a mesh's vertices.
pub fn mesh_bounds(m: &Mesh) -> Option<Rect> {
    let mut it = m.vertices.iter();
    let first = it.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.pos[0], first.pos[1], first.pos[0], first.pos[1]);
    for v in it {
        x0 = x0.min(v.pos[0]);
        y0 = y0.min(v.pos[1]);
        x1 = x1.max(v.pos[0]);
        y1 = y1.max(v.pos[1]);
    }
    Some(Rect::new(
        x0 as f64,
        y0 as f64,
        (x1 - x0) as f64,
        (y1 - y0) as f64,
    ))
}

/// The device-px rectangle an offscreen pass covers: `screen` (logical px) clamped to the
/// viewport and the target, rounded outward with one px of margin. None when nothing is left.
/// Returns `[x, y, width, height]`.
pub fn pass_rect(screen: Rect, viewport: Rect, scale: f64, size: [u32; 2]) -> Option<[u32; 4]> {
    let r = screen.intersection(&viewport)?;
    let clamp = |v: f64, max: u32| v.clamp(0.0, max as f64);
    let x0 = clamp((r.x * scale).floor() - 1.0, size[0]);
    let y0 = clamp((r.y * scale).floor() - 1.0, size[1]);
    let x1 = clamp((r.right() * scale).ceil() + 1.0, size[0]);
    let y1 = clamp((r.bottom() * scale).ceil() + 1.0, size[1]);
    (x1 > x0 && y1 > y0).then_some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
}

pub type SharedScope = Arc<Scope>;

// ---------------------------------------------------------------------------------- GPU

const SHADER: &str = r#"
struct P {
    m: mat4x4<f32>,
    b: vec4<f32>,
    dir: vec2<f32>,
    sigma: f32,
    step: f32,
    taps: i32,
};
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@group(0) @binding(2) var<uniform> p: P;

struct V {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> V {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var o: V;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

@fragment
fn fs_blur(v: V) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(t));
    var acc = vec4<f32>(0.0);
    var wsum = 0.0;
    for (var i = -p.taps; i <= p.taps; i = i + 1) {
        let d = f32(i) * p.step;
        let w = exp(-0.5 * d * d / (p.sigma * p.sigma));
        // `b` is the uv box the blur may read: the whole texture, or a backdrop's layer box.
        let uv = clamp(v.uv + p.dir * d / size, p.b.xy, p.b.zw);
        acc = acc + w * textureSampleLevel(t, s, uv, 0.0);
        wsum = wsum + w;
    }
    return acc / wsum;
}

@fragment
fn fs_color(v: V) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(t, s, v.uv, 0.0);
    var rgb = vec3<f32>(0.0);
    if (c.a > 0.0) {
        rgb = c.rgb / c.a;
    }
    let o = clamp(p.m * vec4<f32>(rgb, c.a) + p.b, vec4<f32>(0.0), vec4<f32>(1.0));
    return vec4<f32>(o.rgb * o.a, o.a);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    m: [f32; 16],
    b: [f32; 4],
    dir: [f32; 2],
    sigma: f32,
    step: f32,
    taps: i32,
    _pad: [i32; 3],
}

/// Most taps per side of a blur; wider kernels skip texels (the linear sampler fills in).
const MAX_TAPS: i32 = 96;

pub struct FilterPipes {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    blur: wgpu::RenderPipeline,
    color: wgpu::RenderPipeline,
}

impl FilterPipes {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> FilterPipes {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("filters"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("filters"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("filters"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("filters"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("filters"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        FilterPipes {
            blur: pipeline("fs_blur"),
            color: pipeline("fs_color"),
            layout,
            sampler,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pass(
        &self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
        params: Params,
        rect: [u32; 4],
    ) {
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("filter params"),
            contents: bytemuck::bytes_of(&params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("filter"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buf.as_entire_binding(),
                },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("filter"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: dst,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.set_scissor_rect(rect[0], rect[1], rect[2], rect[3]);
        pass.draw(0..3, 0..1);
    }

    /// Run `filters` over `src` (a full-size texture), ping-ponging through the two `scratch`
    /// views. Returns the view holding the result: `src` itself when nothing needed drawing.
    /// `px` is device px per world unit, for the blur radius. Every pass draws only inside
    /// `rect` (device px, see [`pass_rect`]); with `confine`, blurs read only inside it too, so
    /// a backdrop filter sees only the area under its layer.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        src: &wgpu::TextureView,
        src_size: [u32; 2],
        scratch: [&wgpu::TextureView; 2],
        filters: &[Filter],
        px: f64,
        rect: [u32; 4],
        confine: bool,
    ) -> wgpu::TextureView {
        let size = [src_size[0] as f32, src_size[1] as f32];
        let read = if confine {
            [
                (rect[0] as f32 + 0.5) / size[0],
                (rect[1] as f32 + 0.5) / size[1],
                ((rect[0] + rect[2]) as f32 - 0.5) / size[0],
                ((rect[1] + rect[3]) as f32 - 0.5) / size[1],
            ]
        } else {
            [0.0, 0.0, 1.0, 1.0]
        };
        let mut cur = src.clone();
        let mut next = 0usize;
        let mut step = |cur: &mut wgpu::TextureView,
                        pipeline: &wgpu::RenderPipeline,
                        params: Params,
                        enc: &mut wgpu::CommandEncoder| {
            let dst = scratch[next];
            self.pass(device, enc, pipeline, cur, dst, params, rect);
            *cur = dst.clone();
            next ^= 1;
        };
        let base = Params {
            m: [0.0; 16],
            b: [0.0; 4],
            dir: [0.0; 2],
            sigma: 1.0,
            step: 1.0,
            taps: 0,
            _pad: [0; 3],
        };
        for f in filters.iter().filter(|f| f.visible) {
            if f.kind == FilterKind::Blur {
                let sigma = sigma_px(f.value, px, 1.0);
                if sigma < 0.05 {
                    continue;
                }
                let want = (sigma * 3.0).ceil() as i32;
                let taps = want.clamp(1, MAX_TAPS);
                let stride = (want as f32 / taps as f32).max(1.0);
                for dir in [[1.0, 0.0], [0.0, 1.0]] {
                    let p = Params {
                        b: read,
                        dir,
                        sigma,
                        step: stride,
                        taps,
                        ..base
                    };
                    step(&mut cur, &self.blur, p, enc);
                }
            } else if let Some(m) = color_matrix(f.kind, f.value) {
                // Columns of the 3x3 colour block; the alpha row stays the identity.
                let mut cols = [0.0f32; 16];
                for r in 0..4 {
                    for c in 0..4 {
                        cols[c * 4 + r] = m[r * 5 + c];
                    }
                }
                let p = Params {
                    m: cols,
                    b: [m[4], m[9], m[14], m[19]],
                    ..base
                };
                step(&mut cur, &self.color, p, enc);
            }
        }
        cur
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01)
    }

    #[test]
    fn matrices_follow_the_filter_effects_spec() {
        let m = |k, v| color_matrix(k, v).unwrap();
        let red = [1.0, 0.0, 0.0, 1.0];
        let gray = apply_matrix(&m(FilterKind::Grayscale, 100.0), red);
        assert!(close(gray, [0.2126, 0.2126, 0.2126, 1.0]), "{gray:?}");
        let half = apply_matrix(&m(FilterKind::Grayscale, 50.0), red);
        assert!(close(half, [0.6063, 0.1063, 0.1063, 1.0]), "{half:?}");
        let inv = apply_matrix(&m(FilterKind::Invert, 100.0), [1.0, 1.0, 1.0, 1.0]);
        assert!(close(inv, [0.0, 0.0, 0.0, 1.0]));
        let bright = apply_matrix(&m(FilterKind::Brightness, 150.0), [0.4, 0.4, 0.4, 1.0]);
        assert!(close(bright, [0.6, 0.6, 0.6, 1.0]));
        let contrast = apply_matrix(&m(FilterKind::Contrast, 200.0), [0.25, 0.5, 0.75, 1.0]);
        assert!(close(contrast, [0.0, 0.5, 1.0, 1.0]), "{contrast:?}");
        let sep = apply_matrix(&m(FilterKind::Sepia, 100.0), [1.0, 1.0, 1.0, 1.0]);
        assert!(close(sep, [1.0, 1.0, 0.937, 1.0]), "{sep:?}");
        let sat0 = apply_matrix(&m(FilterKind::Saturate, 0.0), red);
        assert!(close(sat0, [0.213, 0.213, 0.213, 1.0]));
        let hue = apply_matrix(&m(FilterKind::HueRotate, 120.0), red);
        // Red rotated by 120 degrees lands on green-dominant.
        assert!(hue[1] > hue[0] && hue[1] > hue[2], "{hue:?}");
        // Identity values leave the color alone.
        for (k, v) in [
            (FilterKind::Brightness, 100.0),
            (FilterKind::Contrast, 100.0),
            (FilterKind::Saturate, 100.0),
            (FilterKind::Grayscale, 0.0),
            (FilterKind::Invert, 0.0),
            (FilterKind::Sepia, 0.0),
            (FilterKind::HueRotate, 0.0),
        ] {
            let c = [0.3, 0.6, 0.9, 1.0];
            assert!(close(apply_matrix(&m(k, v), c), c), "{k:?}");
        }
        assert!(color_matrix(FilterKind::Blur, 4.0).is_none());
    }

    #[test]
    fn blur_sigma_is_half_the_radius_at_zoom() {
        assert_eq!(sigma_px(8.0, 1.0, 1.0), 4.0);
        assert_eq!(sigma_px(8.0, 2.0, 2.0), 16.0);
        assert_eq!(sigma_px(-3.0, 1.0, 1.0), 0.0);
    }
}
