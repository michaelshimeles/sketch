//! Drag-to-reorder for the rows of a list in the Style panel (fills, shadows). A grip at the
//! left of a row starts the drag; the row under the pointer shows a line where the dragged one
//! would land, and releasing moves it.

use super::FIELD_H;
use crate::theme;
use egui::Ui;

/// Width of the grip column, including the gap that follows it.
pub(super) const GRIP_W: f32 = 14.0;

/// What a drag carries: the list it came from and the item's index there.
struct Payload {
    scope: &'static str,
    from: usize,
}

/// The id of a row's grip. Stable, so tests can find it.
pub fn grip_id(scope: &str, index: usize) -> egui::Id {
    egui::Id::new(("reorder-grip", scope.to_string(), index))
}

/// Moves `v[from]` so it sits at insertion `slot` of the list as it was before the move
/// (`0` is the front, `v.len()` the end).
pub(super) fn move_to_slot<T>(v: &mut Vec<T>, from: usize, slot: usize) {
    if from >= v.len() {
        return;
    }
    let slot = slot.min(v.len());
    let item = v.remove(from);
    let at = if slot > from { slot - 1 } else { slot };
    v.insert(at.min(v.len()), item);
}

/// Handed to the body of a row so it can place the grip in its first line.
pub(super) struct Grip {
    scope: &'static str,
    index: usize,
    enabled: bool,
}

impl Grip {
    /// Draw the grip, if the list has more than one row.
    pub(super) fn show(&self, ui: &mut Ui) {
        if !self.enabled {
            return;
        }
        let (rect, _) = ui.allocate_exact_size(egui::vec2(GRIP_W, FIELD_H), egui::Sense::hover());
        let r = ui.interact(
            rect,
            grip_id(self.scope, self.index),
            egui::Sense::click_and_drag(),
        );
        if r.drag_started() {
            egui::DragAndDrop::set_payload(
                ui.ctx(),
                Payload {
                    scope: self.scope,
                    from: self.index,
                },
            );
        }
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(if r.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        let p = theme::pal(ui);
        let color = if r.hovered() || r.dragged() {
            p.text
        } else {
            p.tertiary
        };
        // Two columns of three dots.
        for dx in [-2.0, 2.0] {
            for dy in [-4.0, 0.0, 4.0] {
                ui.painter()
                    .circle_filled(rect.center() + egui::vec2(dx, dy), 1.1, color);
            }
        }
        r.on_hover_text("Drag to reorder");
    }
}

/// One reorderable row. `slots` are the insertion slots (see [`move_to_slot`]) for a drop on
/// the row's upper and lower half. A finished drop is stored in `moved` as `(from, slot)`.
pub(super) fn row<R>(
    ui: &mut Ui,
    scope: &'static str,
    index: usize,
    slots: (usize, usize),
    enabled: bool,
    moved: &mut Option<(usize, usize)>,
    body: impl FnOnce(&mut Ui, &Grip) -> R,
) -> R {
    let top = ui.cursor().top();
    let out = body(
        ui,
        &Grip {
            scope,
            index,
            enabled,
        },
    );
    if !enabled {
        return out;
    }
    let spacing = ui.spacing().item_spacing.y;
    let rect = egui::Rect::from_min_max(
        egui::pos2(ui.min_rect().left(), top),
        egui::pos2(ui.max_rect().right(), ui.cursor().top() - spacing),
    );
    let Some(payload) = egui::DragAndDrop::payload::<Payload>(ui.ctx()) else {
        return out;
    };
    let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
        return out;
    };
    if payload.scope != scope || !rect.contains(pos) {
        return out;
    }
    let upper = pos.y < rect.center().y;
    let y = if upper {
        rect.top() - spacing / 2.0
    } else {
        rect.bottom() + spacing / 2.0
    };
    ui.painter()
        .hline(rect.x_range(), y, egui::Stroke::new(2.0, theme::accent()));
    if ui.input(|i| i.pointer.any_released()) {
        *moved = Some((payload.from, if upper { slots.0 } else { slots.1 }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::move_to_slot;

    fn moved(from: usize, slot: usize) -> Vec<char> {
        let mut v = vec!['a', 'b', 'c', 'd'];
        move_to_slot(&mut v, from, slot);
        v
    }

    #[test]
    fn slots_are_positions_in_the_list_before_the_move() {
        assert_eq!(moved(0, 3), ['b', 'c', 'a', 'd']);
        assert_eq!(moved(0, 4), ['b', 'c', 'd', 'a']);
        assert_eq!(moved(3, 0), ['d', 'a', 'b', 'c']);
        assert_eq!(moved(2, 1), ['a', 'c', 'b', 'd']);
        // Dropping next to itself changes nothing.
        assert_eq!(moved(1, 1), ['a', 'b', 'c', 'd']);
        assert_eq!(moved(1, 2), ['a', 'b', 'c', 'd']);
        // Out-of-range input is harmless.
        assert_eq!(moved(9, 0), ['a', 'b', 'c', 'd']);
        assert_eq!(moved(0, 99), ['b', 'c', 'd', 'a']);
    }
}
