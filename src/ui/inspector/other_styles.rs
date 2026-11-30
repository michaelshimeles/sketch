//! The "Other styles" section: CSS declarations an agent wrote that no other section edits
//! (`Style::other_css`), shown as raw `property: value` text. Each row has a remove button that
//! appears on hover. The section is hidden while the list is empty.

use super::{FIELD_H, GAP, apply, section_header};
use crate::editor::Editor;
use crate::mcp::css::kebab;
use crate::model::{Node, NodeId};
use crate::theme;
use egui::{RichText, Ui};

pub(super) fn section(ui: &mut Ui, ed: &mut Editor, ids: &[NodeId], first: &Node) {
    if first.style.other_css.is_empty() {
        return;
    }
    super::separator(ui);
    section_header(ui, "Other styles", |_| {});
    for (i, (key, value)) in first.style.other_css.iter().enumerate() {
        ui.push_id(("other-style", i), |ui| {
            let remove = row(ui, &kebab(key), value);
            if remove {
                remove_declaration(ed, ids, key);
            }
        });
    }
}

/// One declaration. Returns true when its remove button was clicked.
fn row(ui: &mut Ui, property: &str, value: &str) -> bool {
    let mut clicked = false;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), FIELD_H),
        egui::Sense::hover(),
    );
    let hovered = ui.rect_contains_pointer(rect);
    let pal = theme::pal(ui);
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    inner.spacing_mut().item_spacing.x = GAP;
    let btn_w = FIELD_H;
    let text_w = (rect.width() - btn_w - GAP).max(0.0);
    let text = format!("{property}: {value}");
    inner.allocate_ui(egui::vec2(text_w, FIELD_H), |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(text)
                    .monospace()
                    .size(theme::SECONDARY + 1.0)
                    .color(pal.text),
            )
            .truncate(),
        )
        .on_hover_text(format!("{property}: {value}"));
    });
    if hovered {
        clicked = theme::icon_button(&mut inner, theme::Icon::Minus, FIELD_H, false)
            .on_hover_text("Remove declaration")
            .clicked();
    }
    clicked
}

/// Drop one declaration from every selected layer, as a single undo step.
pub(super) fn remove_declaration(ed: &mut Editor, ids: &[NodeId], key: &str) {
    apply(ed, "other styles", ids, |n| {
        n.style.other_css.retain(|(k, _)| k != key);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::model::NodeKind;

    #[test]
    fn removing_a_declaration_is_one_undo_step() {
        let mut ed = Editor::default();
        let mut n = Node::new(NodeId(0), NodeKind::Rect, Rect::new(0.0, 0.0, 50.0, 50.0));
        n.style.other_css = vec![
            ("transform".into(), "rotate(5deg)".into()),
            ("cursor".into(), "pointer".into()),
        ];
        let id = ed.add_node(n, None);
        let steps = ed.history.undo_len();
        remove_declaration(&mut ed, &[id], "transform");
        let left = &ed.doc.get(id).unwrap().style.other_css;
        assert_eq!(left, &vec![("cursor".to_string(), "pointer".to_string())]);
        assert_eq!(ed.history.undo_len(), steps + 1);
        ed.undo();
        assert_eq!(ed.doc.get(id).unwrap().style.other_css.len(), 2);
        assert_eq!(ed.history.undo_len(), steps);
    }
}
