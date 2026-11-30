//! Style panel pieces for text stroke, the drop-shadow mode and per-side border colors.

use super::{
    FIELD_H, GAP, add_remove, apply, caption, color_chip, cols, combo, grid_row, icon_btn,
    num_field, section_header, visibility,
};
use crate::editor::Editor;
use crate::model::{Color, Node, NodeId, NodeKind, ShadowMode, TextStroke};
use crate::theme;
use egui::Ui;

const ORDER: [(bool, &str); 2] = [(true, "Above fill"), (false, "Below fill")];

/// Text stroke (`-webkit-text-stroke`) on text layers: width, color, paint order, visibility.
pub(super) fn text_stroke_section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    if !matches!(first.kind, NodeKind::Text { .. }) {
        return;
    }
    let t = first.style.text_stroke;
    let set = |ed: &mut Editor, f: &dyn Fn(&mut TextStroke)| {
        apply(ed, "text stroke", ids, |n| {
            let t = n.style.text_stroke.get_or_insert_with(TextStroke::default);
            f(t);
            // Editing a hidden stroke shows it again.
            t.visible = true;
        });
    };
    section_header(ui, "Text stroke", |ui| {
        if t.is_some() {
            if add_remove(ui, false, "Remove text stroke") {
                apply(ed, "text stroke", ids, |n| n.style.text_stroke = None);
            }
        } else if add_remove(ui, true, "Add text stroke") {
            apply(ed, "text stroke", ids, |n| {
                n.style.text_stroke = Some(TextStroke::default())
            });
        }
    });
    let Some(t) = t else { return };
    grid_row(ui, |ui| {
        let w = ui.available_width() - FIELD_H - GAP;
        if let Some(c) = color_chip(ui, ed, t.color, w, None).color {
            set(ed, &|t| t.color = c);
        }
        if visibility(ui, t.visible) {
            apply(ed, "text stroke", ids, |n| {
                if let Some(t) = &mut n.style.text_stroke {
                    t.visible = !t.visible;
                }
            });
        }
    });
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        if let Some(v) = num_field(ui, ed, "Width", t.width, 0.1, 0.0..=500.0, w) {
            set(ed, &|t| t.width = v);
        }
        if let Some(v) = combo(ui, "text-stroke-order", t.above_fill, &ORDER, w) {
            set(ed, &|t| t.above_fill = v);
        }
    });
}

/// The Box / Drop menu for outer shadows, shown under the Shadow header when there are any.
pub(super) fn shadow_mode_row(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    if !first.style.shadows.iter().any(|s| !s.inset) {
        return;
    }
    let modes = [
        (ShadowMode::Box, "Box shadow"),
        (ShadowMode::Drop, "Drop shadow"),
    ];
    grid_row(ui, |ui| {
        let w = cols(ui, 2);
        if let Some(m) = combo(ui, "shadow-mode", first.style.shadow_mode, &modes, w) {
            apply(ed, "shadow mode", ids, |n| {
                n.style.shadow_mode = m;
                if m == ShadowMode::Drop {
                    // Drop shadows have no spread.
                    for s in n.style.shadows.iter_mut().filter(|s| !s.inset) {
                        s.spread = 0.0;
                    }
                }
            });
        }
    });
}

/// One color per side, shown under the border when its widths are per side.
pub(super) fn side_colors(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let s = &first.style;
    let boxy = matches!(first.kind, NodeKind::Rect | NodeKind::Frame { .. });
    let Some(base) = s.stroke else { return };
    if !boxy || (s.stroke_sides.is_none() && s.stroke_side_colors.is_none()) {
        return;
    }
    let cur: [Color; 4] = s.stroke_side_colors.unwrap_or([base; 4]);
    let names = ["Top", "Right", "Bottom", "Left"];
    for pair in 0..2 {
        grid_row(ui, |ui| {
            let w = cols(ui, 2);
            for k in 0..2 {
                let i = pair * 2 + k;
                ui.push_id(("side-color", i), |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        if let Some(c) = color_chip(ui, ed, cur[i], w, None).color {
                            apply(ed, "border color", ids, |n| {
                                let mut a = n
                                    .style
                                    .stroke_side_colors
                                    .unwrap_or_else(|| [n.style.stroke.unwrap_or(c); 4]);
                                a[i] = c;
                                n.style.stroke_side_colors =
                                    (!a.iter().all(|x| *x == a[0])).then_some(a);
                                if n.style.stroke_side_colors.is_none() {
                                    n.style.stroke = Some(a[0]);
                                }
                            });
                        }
                        caption(ui, names[i]);
                    });
                });
            }
        });
    }
    if s.stroke_side_colors.is_some()
        && icon_btn(ui, theme::Icon::Corners, true, "Same color on every side")
    {
        apply(ed, "border color", ids, |n| {
            n.style.stroke_side_colors = None
        });
    }
}
