//! The Guides section of the inspector, shown for frames: layout guides (grid, columns, rows)
//! drawn over the frame on the canvas. They are not part of the design and never export.

use super::{
    FIELD_H, GAP, add_remove, apply, color_chip, cols, combo, grid_row, num_field,
    section_header_add, visibility,
};
use crate::editor::Editor;
use crate::model::{Guide, GuideAlign, GuideKind, Node, NodeId};
use crate::render::guides::MAX_TRACKS;
use egui::Ui;

const KINDS: [(GuideKind, &str); 3] = [
    (GuideKind::Grid, "Grid"),
    (GuideKind::Columns, "Columns"),
    (GuideKind::Rows, "Rows"),
];

const ALIGNS: [(GuideAlign, &str); 4] = [
    (GuideAlign::Stretch, "Stretch"),
    (GuideAlign::Start, "Start"),
    (GuideAlign::Center, "Center"),
    (GuideAlign::End, "End"),
];

pub(super) fn section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    let mut add = false;
    let title = section_header_add(ui, "Guides", first.style.guides.is_empty(), |ui| {
        add = add_remove(ui, true, "Add guide");
    });
    if add || title {
        apply(ed, "guides", ids, |n| {
            // New entries go on top, like a new shadow.
            n.style.guides.insert(0, Guide::default());
        });
    }
    for (i, g) in first.style.guides.clone().into_iter().enumerate() {
        ui.push_id(("guide", i), |ui| row(ui, ed, ids, i, &g));
    }
}

fn row(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], i: usize, g: &Guide) {
    // Editing a hidden guide shows it again, as for shadows.
    let set = |ed: &mut Editor, f: &dyn Fn(&mut Guide)| {
        apply(ed, "guides", ids, |n| {
            if let Some(s) = n.style.guides.get_mut(i) {
                f(s);
                s.visible = true;
            }
        });
    };
    grid_row(ui, |ui| {
        let kind_w = 84.0;
        if let Some(k) = combo(ui, "guide-kind", g.kind, &KINDS, kind_w) {
            set(ed, &|s| s.kind = k);
        }
        let w = (ui.available_width() - (FIELD_H + GAP) * 2.0).max(40.0);
        if let Some(c) = color_chip(ui, ed, g.color, w, None).color {
            set(ed, &|s| s.color = c);
        }
        if visibility(ui, g.visible) {
            apply(ed, "guides", ids, |n| {
                if let Some(s) = n.style.guides.get_mut(i) {
                    s.visible = !s.visible;
                }
            });
        }
        if add_remove(ui, false, "Remove guide") {
            apply(ed, "guides", ids, |n| {
                if i < n.style.guides.len() {
                    n.style.guides.remove(i);
                }
            });
        }
    });
    match g.kind {
        GuideKind::Grid => grid_row(ui, |ui| {
            let w = cols(ui, 2);
            if let Some(v) = num_field(ui, ed, "Size", g.size, 0.5, 1.0..=1e4, w) {
                set(ed, &|s| s.size = v);
            }
        }),
        GuideKind::Columns | GuideKind::Rows => {
            grid_row(ui, |ui| {
                let w = cols(ui, 2);
                if let Some(v) = num_field(
                    ui,
                    ed,
                    "Count",
                    f64::from(g.count),
                    0.2,
                    1.0..=f64::from(MAX_TRACKS),
                    w,
                ) {
                    set(ed, &|s| s.count = v.round().max(1.0) as u32);
                }
                // Stretch sizes the tracks itself.
                ui.add_enabled_ui(g.align != GuideAlign::Stretch, |ui| {
                    if let Some(v) = num_field(ui, ed, "Track", g.size, 0.5, 0.0..=1e4, w) {
                        set(ed, &|s| s.size = v);
                    }
                });
            });
            grid_row(ui, |ui| {
                let w = cols(ui, 2);
                if let Some(v) = num_field(ui, ed, "Gap", g.gap, 0.5, 0.0..=1e4, w) {
                    set(ed, &|s| s.gap = v);
                }
                if let Some(v) = num_field(ui, ed, "Margin", g.margin, 0.5, 0.0..=1e4, w) {
                    set(ed, &|s| s.margin = v);
                }
            });
            grid_row(ui, |ui| {
                let w = cols(ui, 2);
                if let Some(a) = combo(ui, "guide-align", g.align, &ALIGNS, w) {
                    set(ed, &|s| s.align = a);
                }
            });
        }
    }
}
