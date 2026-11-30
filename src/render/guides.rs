//! Layout guides: grids, columns and rows drawn over a frame on the interactive canvas.
//! They live in the overlay mesh only, so PNG, SVG, PDF and video export never see them.

use super::mesh::MeshBuilder;
use super::scene::{View, rgba};
use crate::geom::Rect;
use crate::model::{Guide, GuideAlign, GuideKind};

/// Tracks past this count add nothing a person can see; it also bounds the work per frame.
pub const MAX_TRACKS: u32 = 1024;
/// A grid cell smaller than this many screen pixels turns into a flat wash, so skip it.
const MIN_CELL_PX: f64 = 3.0;

/// Start and length of each track of a Columns or Rows guide along an axis of `extent`.
///
/// Stretch splits the space left after the margins and gaps evenly. Start, Center and End
/// use the guide's `size` for every track: Start and End hold the margin from their edge,
/// Center ignores it.
pub fn tracks(g: &Guide, extent: f64) -> Vec<(f64, f64)> {
    let count = g.count.clamp(1, MAX_TRACKS);
    let n = f64::from(count);
    let gap = g.gap.max(0.0);
    let margin = g.margin.max(0.0);
    let (first, len) = match g.align {
        GuideAlign::Stretch => (margin, (extent - 2.0 * margin - (n - 1.0) * gap) / n),
        align => {
            let len = g.size.max(0.0);
            let total = n * len + (n - 1.0) * gap;
            let first = match align {
                GuideAlign::Start => margin,
                GuideAlign::Center => (extent - total) / 2.0,
                _ => extent - margin - total,
            };
            (first, len)
        }
    };
    if len <= 0.0 {
        return Vec::new();
    }
    (0..count)
        .map(|i| (first + f64::from(i) * (len + gap), len))
        .collect()
}

/// Draw every visible guide of every visible frame, clipped to the frame and the canvas.
pub(super) fn draw(mb: &mut MeshBuilder, v: &View) {
    let canvas = v.canvas_rect();
    for id in v.doc.paint_order() {
        let Some(n) = v.doc.get(id) else { continue };
        if !n.is_frame() || n.style.guides.iter().all(|g| !g.visible) {
            continue;
        }
        if !v.doc.is_effectively_visible(id) {
            continue;
        }
        let Some(wr) = v.doc.world_rect(id) else {
            continue;
        };
        let Some(clip) = v.rect_to_screen(&wr).intersection(&canvas) else {
            continue;
        };
        mb.set_clip(Some(clip));
        for g in n.style.guides.iter().filter(|g| g.visible) {
            draw_guide(mb, v, g, &wr, &clip);
        }
    }
    // Hand the clip back to the canvas for the overlay that follows.
    mb.set_clip(Some(canvas));
}

/// One guide over the frame at world rect `wr`; `clip` is the visible part in screen space.
fn draw_guide(mb: &mut MeshBuilder, v: &View, g: &Guide, wr: &Rect, clip: &Rect) {
    let color = rgba(g.color);
    let z = v.camera.zoom;
    let origin = v.camera.world_to_screen(wr.min()) + v.offset;
    match g.kind {
        GuideKind::Grid => {
            if g.size < 1.0 || g.size * z < MIN_CELL_PX {
                return;
            }
            // Lines on cell edges, one physical-ish pixel wide.
            let step = g.size * z;
            let first_x = ((clip.x - origin.x) / step).floor().max(0.0) as u32;
            let last_x = ((clip.right() - origin.x) / step).ceil().max(0.0) as u32;
            for i in first_x..=last_x.min((wr.w / g.size).floor() as u32) {
                let x = origin.x + f64::from(i) * step;
                mb.rect(Rect::new(x - 0.5, clip.y, 1.0, clip.h), color);
            }
            let first_y = ((clip.y - origin.y) / step).floor().max(0.0) as u32;
            let last_y = ((clip.bottom() - origin.y) / step).ceil().max(0.0) as u32;
            for i in first_y..=last_y.min((wr.h / g.size).floor() as u32) {
                let y = origin.y + f64::from(i) * step;
                mb.rect(Rect::new(clip.x, y - 0.5, clip.w, 1.0), color);
            }
        }
        GuideKind::Columns => {
            for (start, len) in tracks(g, wr.w) {
                let x = origin.x + start * z;
                if x > clip.right() || x + len * z < clip.x {
                    continue;
                }
                mb.rect(Rect::new(x, clip.y, len * z, clip.h), color);
            }
        }
        GuideKind::Rows => {
            for (start, len) in tracks(g, wr.h) {
                let y = origin.y + start * z;
                if y > clip.bottom() || y + len * z < clip.y {
                    continue;
                }
                mb.rect(Rect::new(clip.x, y, clip.w, len * z), color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(count: u32, size: f64, gap: f64, margin: f64, align: GuideAlign) -> Guide {
        Guide {
            kind: GuideKind::Columns,
            count,
            size,
            gap,
            margin,
            align,
            ..Guide::default()
        }
    }

    #[test]
    fn twelve_stretched_columns_split_the_frame() {
        let t = tracks(&cols(12, 0.0, 16.0, 0.0, GuideAlign::Stretch), 1200.0);
        let w = (1200.0 - 11.0 * 16.0) / 12.0;
        assert_eq!(t.len(), 12);
        for (i, (x, len)) in t.iter().enumerate() {
            assert!((len - w).abs() < 1e-9);
            assert!((x - i as f64 * (w + 16.0)).abs() < 1e-9);
        }
        let (x, len) = t[11];
        assert!(
            (x + len - 1200.0).abs() < 1e-9,
            "last track ends at the edge"
        );
    }

    #[test]
    fn stretch_honors_margin_on_both_sides() {
        let t = tracks(&cols(4, 0.0, 10.0, 20.0, GuideAlign::Stretch), 400.0);
        assert!((t[0].0 - 20.0).abs() < 1e-9);
        let (x, len) = t[3];
        assert!((x + len - 380.0).abs() < 1e-9);
    }

    #[test]
    fn start_center_end_use_track_size() {
        let (c, g) = (3, 10.0);
        let start = tracks(&cols(c, 50.0, g, 8.0, GuideAlign::Start), 400.0);
        assert_eq!(start[0], (8.0, 50.0));
        assert_eq!(start[1], (68.0, 50.0));
        let total = 3.0 * 50.0 + 2.0 * g;
        let center = tracks(&cols(c, 50.0, g, 8.0, GuideAlign::Center), 400.0);
        assert!((center[0].0 - (400.0 - total) / 2.0).abs() < 1e-9);
        let end = tracks(&cols(c, 50.0, g, 8.0, GuideAlign::End), 400.0);
        let (x, len) = end[2];
        assert!((x + len - 392.0).abs() < 1e-9);
    }

    #[test]
    fn degenerate_guides_make_no_tracks() {
        // Margins and gaps that eat the whole frame, or a zero track size.
        assert!(tracks(&cols(12, 0.0, 16.0, 0.0, GuideAlign::Stretch), 100.0).is_empty());
        assert!(tracks(&cols(3, 0.0, 4.0, 0.0, GuideAlign::Start), 100.0).is_empty());
    }

    #[test]
    fn huge_counts_are_capped() {
        let t = tracks(&cols(u32::MAX, 1.0, 0.0, 0.0, GuideAlign::Start), 10.0);
        assert_eq!(t.len(), MAX_TRACKS as usize);
    }
}
